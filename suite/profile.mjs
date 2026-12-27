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

// Coordinates are not grants. Call the target's authenticated resolver on every open.
// Never turn a URL from a game, a crash log or a CI manifest into a navigation link.
export async function resolveEvidence(s,profile,name,locator,authorize){
  const p=validate(s,profile)
  requireThat(['lode','smelter'].includes(name),'unsupported_target')
  const product=p.products[name]
  const common=['installation_id','project_id','local_project']
  const fields=name==='lode'?['depot_id','revision','path']:['pipeline_id','run_id','attempt_id','path','size','sha256']
  if(name==='lode'&&Object.hasOwn(locator??{},'object_id'))fields.push('object_id')
  const v=structuredClone(locator)
  exact(v,common.concat(fields))
  requireThat(v.installation_id===product.installation_id&&v.local_project===product.local_project&&
    v.project_id===p.project_id,'binding_mismatch')
  requireThat(typeof v.path==='string'&&v.path.length<=1024&&
    v.path.split('/').every(part=>part&&part!=='.'&&part!=='..'&&!/[\\:\x00-\x1f]/.test(part)))
  if(name==='lode'){
    if(Object.hasOwn(v,'object_id'))requireThat(typeof v.object_id==='string'&&/^[a-f0-9]{64}$/.test(v.object_id))
    requireThat(v.depot_id===product.depot_id&&Number.isSafeInteger(v.revision)&&v.revision>0)
  }else{
    requireThat([v.pipeline_id,v.run_id,v.attempt_id].every(uuid)&&Number.isSafeInteger(v.size)&&
      v.size>=0&&typeof v.sha256==='string'&&/^[a-f0-9]{64}$/.test(v.sha256))
  }
  const op=name==='lode'?'revision.read':'runs.read'
  if(name==='lode')requireThat(product.capabilities.includes('path.read'),'unsupported_operation')
  requireThat(product.capabilities.includes(op)&&typeof authorize==='function','unsupported_operation')
  const result=await authorize({name,origin:s[name].origin,operation:op,locator:structuredClone(v)})
  requireThat(result?.allowed===true&&Object.keys(v).every(k=>result.locator?.[k]===v[k]),'denied')
  return v
}
