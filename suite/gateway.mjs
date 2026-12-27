// Operator-selected, private listener. The browser never sends a locator,
// identity, build URL or target certificate to Shnir.
import {createServer} from 'node:https'
import {randomBytes,X509Certificate} from 'node:crypto'
import {once} from 'node:events'
import {readFileSync} from 'node:fs'
import {isAbsolute,join} from 'node:path'
import {isIP} from 'node:net'
import {DatabaseSync} from 'node:sqlite'
import {isDeepStrictEqual as same} from 'node:util'
import {createSecureContext} from 'node:tls'
import {validate,digest,evidenceRequest,requireThat as need} from './profile.mjs'

const sha=s=>typeof s==='string'&&/^[a-f0-9]{64}$/.test(s)
const valid=s=>typeof s==='string'&&/^[a-f0-9]{32}$/.test(s)
function fields(v,keys){
  need(v&&Object.getPrototypeOf(v)===Object.prototype&&same(Object.keys(v).sort(),keys.split(' ').sort()))
}
function file(path){
  need(typeof path==='string'&&isAbsolute(path))
  return readFileSync(path)
}
function identity(person,name,profile){
  const entry=profile.products[name]
  need(person.kind==='human'&&person.iss===profile.issuer&&person.clientId===entry.client_id&&
    person.installation===entry.installation_id&&person.local===entry.local_project&&
    person.project===profile.project_id&&typeof person.sub==='string'&&person.sub.length>0&&
    Number.isSafeInteger(person.until)&&person.until>Date.now(),'denied')
}
function coords(p){
  return {installation_id:p.installation_id,project_id:p.project_id,local_project:p.local_project}
}

// Resolve the issue through a specific trusted publisher import, not the most
// recent event in a group. Never read a user-provided link from the envelope.
function imported(data,project,build){
  const db=new DatabaseSync(join(data,'shnir.db'),{readOnly:true})
  try{
    return db.prepare(`SELECT e.issue, i.revision, b.manifest FROM events e
      JOIN projects p ON p.id=e.project AND p.archived=0
      JOIN issues i ON i.project=e.project AND i.id=e.issue
      JOIN builds b ON b.project=e.project AND b.id=json_extract(e.payload,'$.build_id')
      WHERE e.project=? AND e.id=? AND e.trust='trusted' AND b.id=?
      AND json_extract(e.payload,'$.tags.report_sha256')=json_extract(b.manifest,'$.report_sha256')`
    ).get(project,'sm-'+build,build)
  }finally{db.close()}
}

export function gateway(config,suite,profile){
  if(config.navigation===undefined||config.navigation===false)return null
  const p=validate(suite,profile)
  const {shnir,lode,smelter}=p.products
  const n=structuredClone(config.navigation)
  fields(n,'version origin bind ca cert key peers catalog catalog_sha256')
  need(n.version===1&&isAbsolute(config.data)&&shnir.capabilities.includes('detail.read'),'unsupported_operation')
  const url=new URL(n.origin)
  need(url.protocol==='https:'&&url.origin===n.origin&&url.port!=='0'&&typeof n.bind==='string'&&n.bind&&
    ![p.issuer,...Object.values(p.products).map(v=>v.origin)].includes(n.origin))
  need(new Set([p.issuer,...Object.values(p.products).map(v=>v.origin)].map(v=>new URL(v).hostname)).size===4)
  const tls={ca:file(n.ca),cert:file(n.cert),key:file(n.key),minVersion:'TLSv1.3',requestCert:true,rejectUnauthorized:true}
  createSecureContext(tls)
  const serverCert=new X509Certificate(tls.cert)
  need(Date.parse(serverCert.validFrom)<=Date.now()&&Date.parse(serverCert.validTo)>Date.now()&&
    (isIP(url.hostname)?serverCert.checkIP(url.hostname):serverCert.checkHost(url.hostname,{subject:'never'})),'binding_mismatch')
  const names=Object.freeze(Object.keys(n.peers))
  need(names.length>0&&new Set(Object.values(n.peers)).size===names.length)
  for(const name of names){
    need(['lode','smelter'].includes(name)&&sha(n.peers[name])&&digest(serverCert.raw)!==n.peers[name])
    const product=p.products[name]
    if(name==='smelter')need(product.adapter_version==='1.0'&&product.product_version==='1.4.1'&&
      ['runs.read','channel.package'].every(op=>product.capabilities.includes(op)),'unsupported_operation')
    else need(product.capabilities.includes('revision.read'),'unsupported_operation')
  }
  const bytes=file(n.catalog)
  need(digest(bytes)===n.catalog_sha256,'trust_mismatch')
  const catalog=JSON.parse(bytes)
  fields(catalog,'version binding builds')
  need(catalog.version===1&&Array.isArray(catalog.builds)&&catalog.builds.length>0&&catalog.builds.length<=512)
  need(same(catalog.binding,{issuer:p.issuer,project_id:p.project_id,shnir:shnir.installation_id,
    smelter:smelter.installation_id,lode:lode.installation_id}),'binding_mismatch')
  const issues=new Map()
  for(const entry of catalog.builds){
    fields(entry,'build_id issue_revision pipeline_id channel source')
    need(sha(entry.build_id))
    const row=imported(config.data,shnir.local_project,entry.build_id)
    need(row&&valid(row.issue)&&Number.isSafeInteger(row.revision)&&row.revision>0&&
      entry.issue_revision===row.revision&&!issues.has(row.issue),'binding_mismatch')
    const m=JSON.parse(row.manifest)
    const {ci,package:pkg}=m
    need(m.schema_version===1&&m.build_id===entry.build_id&&sha(m.report_sha256)&&
      ci.provider==='smelter'&&ci.instance===smelter.instance&&ci.project===smelter.local_project&&
      digest(JSON.stringify([ci.instance,ci.project,ci.run_id,ci.attempt_id,'game.jsonl',0]))===m.build_id,'binding_mismatch')
    const build={...coords(smelter),pipeline_id:entry.pipeline_id,run_id:ci.run_id,
      attempt_id:ci.attempt_id,path:pkg.name,size:pkg.size,sha256:pkg.sha256}
    evidenceRequest(suite,profile,'smelter',build)
    const targets={}
    if(names.includes('smelter')){
      const c=entry.channel
      fields(c,'name assignment_id')
      need(['qa','release-candidate'].includes(c.name)&&(!m.channel||m.channel===c.name)&&
        typeof c.assignment_id==='string'&&/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(c.assignment_id)&&
        /[1-9a-f]/.test(c.assignment_id),'binding_mismatch')
      targets.smelter={locator:build,channel:c}
    }else need(entry.channel===null)
    if(names.includes('lode')){
      const ref=entry.source
      fields(ref,'depot_id revision path object_id')
      const host=new URL(lode.origin)
      const sources=m.sources.filter(s=>s.kind==='lode'&&s.instance===host.hostname&&
        (s.port??443)===Number(host.port||443)&&s.depot===lode.depot&&s.branch===suite.lode.branch&&
        s.revision===ref.revision&&s.shelf_id===undefined&&s.shelf_version===undefined)
      need(sources.length===1&&sha(ref.object_id),'binding_mismatch')
      const locator={...coords(lode),branch:suite.lode.branch,...ref}
      evidenceRequest(suite,profile,'lode',locator)
      targets.lode={locator}
    }else need(entry.source===null)
    issues.set(row.issue,{row,build:entry.build_id,targets})
  }
  function trusted(){
    need(digest(file(n.catalog))===n.catalog_sha256&&digest(file(config.suite))===config.suite_sha256&&
      digest(file(config.profile))===config.profile_sha256,'trust_mismatch')
  }
  function has(card){
    const link=issues.get(card.issue_id)
    if(!link||card.revision!==link.row.revision||card.installation_id!==shnir.installation_id||
      card.local_project!==shnir.local_project||card.project_id!==p.project_id)return false
    trusted()
    return same(link.row,imported(config.data,shnir.local_project,link.build))
  }
  const pending=new Map()
  function clear(){
    for(const [id,v] of pending)if(v.until<=Date.now())pending.delete(id)
  }
  async function launch(name,issue,owner,confirm,active){
    need(names.includes(name)&&issues.has(issue),'unsupported_operation')
    identity(owner,'shnir',p)
    const card=await confirm()
    need(active()===true&&card.issue_id===issue&&has(card)&&typeof owner.sid==='string'&&owner.sid)
    clear()
    need(pending.size<512)
    const id=randomBytes(16).toString('hex'),now=Date.now()
    pending.set(id,{name,issue,confirm,active,sub:owner.sub,sidHash:digest(owner.sid),
      until:Math.min(now+30000,owner.until),limit:Math.min(now+300000,owner.until)})
    return p.products[name].origin+'/linked/'+id
  }
  async function exchange(input,name){
    fields(input,'v action id name person')
    const {v,action,id,person}=input
    need(v===1&&name===input.name&&valid(id)&&['accept','confirm'].includes(action))
    fields(person,'kind iss sub sid_hash until installation clientId project local')
    identity(person,name,p)
    const flow=pending.get(id)
    need(flow&&flow.name===name&&person.sub===flow.sub&&sha(person.sid_hash)&&person.sid_hash!==flow.sidHash)
    const accept=action==='accept'
    need(accept?!flow.person:same(flow.person,person))
    // Consume synchronously before the first await. Concurrent confirmations
    // are refused. A failed round trip cannot resurrect an old reservation.
    need(!flow.busy)
    flow.busy=true
    try{
      need(flow.until>Date.now()&&flow.active()===true)
      const card=await flow.confirm()
      need(card.issue_id===flow.issue&&has(card)&&flow.active()===true&&pending.get(id)===flow&&
        flow.until>Date.now()&&person.until>Date.now())
      if(accept){
        flow.person=person
        flow.until=Math.min(flow.limit,person.until)
        return {v,id,...issues.get(flow.issue).targets[name]}
      }
      return {v,id,ok:true}
    }catch(error){pending.delete(id);throw error}
    finally{flow.busy=false}
  }
  async function start(){
    const server=createServer({...tls,requestTimeout:6000,headersTimeout:5000},(req,res)=>{
      res.setHeader('content-type','application/json')
      res.setHeader('cache-control','no-store')
      async function handle(){
        need(req.method==='POST'&&req.url==='/v1/navigation'&&req.headers.host===url.host&&
          req.headers['content-type']==='application/json'&&req.socket.authorized)
        const remote=req.socket.getPeerCertificate()
        need(Date.parse(remote.valid_to)>Date.now()&&Date.parse(serverCert.validTo)>Date.now())
        const pin=digest(remote.raw)
        const name=names.find(k=>n.peers[k]===pin)
        need(name)
        const parts=[]
        let size=0
        for await(const part of req){size+=part.length;need(size<=8192);parts.push(part)}
        return exchange(JSON.parse(Buffer.concat(parts).toString('utf8')),name)
      }
      handle().then(result=>res.end(JSON.stringify(result)),()=>res.writeHead(403).end('{"error":"denied"}'))
    })
    server.setTimeout(8000,socket=>socket.destroy())
    server.listen(Number(url.port||443),n.bind)
    await once(server,'listening')
    const timer=setInterval(clear,5000)
    return async()=>{
      clearInterval(timer)
      pending.clear()
      const done=once(server,'close')
      server.close()
      server.closeAllConnections()
      await done
    }
  }
  return {has,launch,start,names,diagnostics:{configured:true,protocol:1,targets:names,bindings:issues.size,
    online_checked:false,launch_seconds:30,max_session_seconds:300}}
}
