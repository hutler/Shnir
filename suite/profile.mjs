import {createHash} from 'node:crypto'
import {readFileSync} from 'node:fs'

export const release='1.0.0-rc.2'
export const issuerRevision='c49e7d6c680916de46d249f4129b60a12a844cbe'
export const digest=bytes=>createHash('sha256').update(bytes).digest('hex')
export function requireThat(ok,code='invalid_profile') {
  if(!ok)throw Object.assign(Error(code),{code})
}
const exact=(v,names)=>requireThat(v&&typeof v==='object'&&!Array.isArray(v)&&
  Object.keys(v).length===names.length&&names.every(k=>Object.hasOwn(v,k)))
const id=v=>typeof v==='string'&&/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,95}$/.test(v)
const uuid=v=>typeof v==='string'&&/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(v)&&/[1-9a-f]/.test(v)
const alias=v=>typeof v==='string'&&/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/.test(v)
function origin(s){
  requireThat(typeof s==='string'&&/^https:\/\/[a-zA-Z0-9.-]+(:[0-9]{1,5})?$/.test(s))
  const u=new URL(s)
  requireThat(u.origin===s&&u.port!=='0')
  return u.hostname
}
export function validate(s,profile){
  exact(s,['schema_version','project','shnir','smelter','lode'])
  exact(profile,['schema_version','issuer','installations'])
  const {issuer,installations}=profile
  requireThat(s.schema_version===1&&profile.schema_version===1&&alias(s.project)&&Array.isArray(installations))
  const host=origin(issuer),products={},ids=new Set(),clients=new Set(),aliases=new Set()
  for(const entry of installations){
    exact(entry,['product','instance','installation_id','origin','client_id','adapter_version',
      'product_version','contract_version','capability_version','capabilities','projects'])
    const {product,instance,installation_id,client_id,capabilities,projects}=entry
    const name=product+'/'+instance
    requireThat(['shnir','smelter','lode'].includes(product)&&alias(instance)&&id(installation_id)&&
      typeof client_id==='string'&&/^[a-zA-Z0-9_-]{1,256}$/.test(client_id)&&alias(entry.product_version)&&typeof entry.adapter_version==='string'&&
      alias(entry.adapter_version.replaceAll('+','-'))&&Array.isArray(capabilities)&&capabilities.every(alias)&&
      new Set(capabilities).size===capabilities.length&&Array.isArray(projects)&&projects.length>0)
    requireThat(entry.contract_version===1&&entry.capability_version===1,'unsupported_version')
    requireThat(origin(entry.origin)!==host&&!ids.has(installation_id)&&!clients.has(client_id)&&
      !aliases.has(name),'binding_mismatch')
    ids.add(installation_id)
    clients.add(client_id)
    aliases.add(name)
    const seen=new Set(),locals=new Set()
    for(const m of projects){
      exact(m,['project_id','local_project',...product==='lode'?['depot','depot_id']:[]])
      requireThat(id(m.project_id)&&id(m.local_project)&&!seen.has(m.project_id)&&!locals.has(m.local_project))
      if(product==='lode')requireThat(m.depot===m.local_project&&Number.isSafeInteger(m.depot_id)&&m.depot_id>0)
      seen.add(m.project_id)
      locals.add(m.local_project)
    }
    const app=s[product],key={shnir:'project_id',smelter:'project',lode:'depot'}[product]
    exact(app,['instance','origin',key,...product==='lode'?['branch']:[]])
    if(app.instance!==instance)continue
    if(product==='lode'){
      requireThat(entry.product_version==='0.5.4'&&entry.adapter_version==='1.0+psina.740450a4','unsupported_version')
      requireThat(capabilities.every(v=>['revision.read','shelf.propose'].includes(v)),'unsupported_operation')
    }
    if(product==='shnir')requireThat(capabilities.every(v=>['summary.read','operator','raw.read'].includes(v)),'unsupported_operation')
    const mapping=projects.find(m=>m.local_project===app[key])
    requireThat(mapping&&app.origin===entry.origin,'binding_mismatch')
    products[product]={...entry,...mapping}
  }
  const project_id=products.shnir?.project_id
  requireThat(project_id&&products.smelter?.project_id===project_id&&products.lode?.project_id===project_id,'binding_mismatch')
  requireThat(typeof s.lode.branch==='string'&&/^[\w][\w./-]{0,127}$/.test(s.lode.branch)&&
    !s.lode.branch.split('/').some(v=>!v||v==='..'||v==='.'))
  requireThat(products.shnir.product_version===release&&products.shnir.adapter_version==='1.0'&&
    products.shnir.capabilities.includes('summary.read'),'unsupported_version')
  return {issuer,project_id,web_origin:s.shnir.origin,products}
}

export function bindingId(p){
  const entry=p.products.shnir
  return digest(JSON.stringify([p.issuer,p.project_id,entry.installation_id,entry.local_project,entry.client_id]))
}

// Pins come from operator-owned storage, never the portable profile.
export function loadProfile(suite,profile,trust){
  const first=readFileSync(suite),second=readFileSync(profile)
  requireThat(digest(first)===trust.suite_sha256&&digest(second)===trust.profile_sha256,'trust_mismatch')
  const s=JSON.parse(first),profileData=JSON.parse(second)
  return {s,p:validate(s,profileData),profile:profileData}
}

// Compare exact, previously validated coordinates. This pure comparison grants no rights.
export function checkCoordinates(expected,actual){
  requireThat(actual&&Object.keys(expected).every(k=>actual[k]===expected[k]),'denied')
}

// Internal post-authorization check. A target adapter must obtain observed
// metadata from the resource in the same authorized read, never from the
// request or the cached preview. This function returns neither data nor a URL.
export async function checkEvidenceAtTarget(request,authorize){
  const expected=structuredClone(request)
  const {name,locator:v}=expected
  requireThat(['lode','smelter'].includes(name)&&typeof authorize==='function','unsupported_operation')
  if(name==='lode')requireThat(expected.operation==='revision.read','unsupported_operation')
  let result
  try{result=await authorize(structuredClone(expected))}
  catch{requireThat(false,'denied')}
  requireThat(result?.allowed===true,'denied')
  checkCoordinates(v,result.locator)
  const actual=result.observed
  if(name==='lode'){
    checkCoordinates({installation_id:v.installation_id,depot:v.local_project,depot_id:v.depot_id,
      branch:v.branch,revision:v.revision,path:v.path},actual)
    requireThat(Number.isSafeInteger(actual.depot_id)&&actual.depot_id>0&&
      typeof actual.object_id==='string'&&/^[a-f0-9]{64}$/.test(actual.object_id),'denied')
    if(Object.hasOwn(v,'object_id'))requireThat(actual.object_id===v.object_id,'denied')
  }else{
    requireThat(typeof actual?.sha256==='string'&&/^[a-f0-9]{64}$/.test(actual.sha256)&&
      actual.sha256===v.sha256&&actual.size===v.size&&actual.path===v.path,'denied')
  }
}

// Reserving a locator does not authorize navigation.
// Never turn a URL from a game, a crash log or a CI manifest into a navigation link.
export async function resolveEvidence(s,profile,name,locator,authorize){
  const p=validate(s,profile)
  requireThat(['lode','smelter'].includes(name),'unsupported_target')
  const product=p.products[name]
  const common=['installation_id','project_id','local_project']
  const fields=name==='lode'?['depot_id','revision','path']:['pipeline_id','run_id','attempt_id','path','size','sha256']
  if(name==='lode'){
    fields.push('branch')
    if(Object.hasOwn(locator??{},'object_id'))fields.push('object_id')
  }
  const v=structuredClone(locator)
  exact(v,common.concat(fields))
  requireThat(v.installation_id===product.installation_id&&v.local_project===product.local_project&&
    v.project_id===p.project_id,'binding_mismatch')
  requireThat(typeof v.path==='string'&&v.path.length<=1024&&
    v.path.split('/').every(part=>part&&part!=='.'&&part!=='..'&&!/[\\:\x00-\x1f]/.test(part)))
  if(name==='lode'){
    if(Object.hasOwn(v,'object_id'))requireThat(typeof v.object_id==='string'&&/^[a-f0-9]{64}$/.test(v.object_id))
    requireThat(Number.isSafeInteger(v.revision)&&v.revision>0&&Number.isSafeInteger(v.depot_id)&&v.depot_id>0)
    requireThat(v.branch===s.lode.branch&&v.depot_id===product.depot_id,'binding_mismatch')
  }else{
    requireThat([v.pipeline_id,v.run_id,v.attempt_id].every(uuid)&&Number.isSafeInteger(v.size)&&
      v.size>=0&&typeof v.sha256==='string'&&/^[a-f0-9]{64}$/.test(v.sha256))
  }
  const op=name==='lode'?'revision.read':'runs.read'
  // M10 can preview a registered revision but cannot attest the active depot ID.
  // Pinned reads use revision.read only. A path grant cannot fill that gap.
  if(name==='lode')requireThat(product.adapter_version!=='1.0+psina.740450a4','unsupported_operation')
  // The trusted build has no detail.read contract. validate() rejects profiles
  // claiming this assignment even when an operator or raw grant is present.
  requireThat(p.products.shnir.capabilities.includes('detail.read')&&product.capabilities.includes(op)&&
    typeof authorize==='function','unsupported_operation')
  await checkEvidenceAtTarget({name,origin:s[name].origin,operation:op,locator:v},authorize)
  return v
}
