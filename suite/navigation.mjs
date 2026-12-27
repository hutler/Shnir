// Embedded, server-side only. Each target authenticates its own browser and
// retains its own reader. The URL is an issue coordinate, never a credential.
import {isDeepStrictEqual as same} from 'node:util'
import {validate,evidenceRequest,checkEvidenceAtTarget,checkCoordinates,requireThat} from './profile.mjs'
const need=v=>requireThat(v,'denied')
const names=['lode','smelter']
const supported=name=>requireThat(names.includes(name),'unsupported_operation')
const valid=id=>typeof id==='string'&&/^[a-f0-9]{32}$/.test(id)

export function navigation(suite,profile,records){
  const {issuer,project_id,products}=validate(structuredClone(suite),structuredClone(profile))
  const shnir=products.shnir
  need(shnir.capabilities.includes('detail.read'))
  need(new Set(Object.values(products).map(p=>new URL(p.origin).hostname)).size===3)
  const links=new Map(),waiting=new Map()
  for(const record of structuredClone(records)){
    const {issue_id,revision}=record
    need(valid(issue_id)&&!links.has(issue_id)&&Number.isSafeInteger(revision)&&revision>=0)
    const source={installation_id:shnir.installation_id,project_id,local_project:shnir.local_project,issue_id,revision}
    checkCoordinates(source,record)
    const requests={}
    for(const name of names){
      const request=evidenceRequest(suite,profile,name,record[name])
      need(products[name].capabilities.includes(request.operation))
      requests[name]=request
    }
    need(requests.lode.locator.object_id&&products.smelter.capabilities.includes('channel.package'))
    need(['qa','release-candidate'].includes(record.channel?.name)&&
      typeof record.channel.assignment_id==='string'&&/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(record.channel.assignment_id))
    links.set(issue_id,{requests,source,channel:record.channel})
  }
  function identity(person,name){
    const p=products[name]
    need(person.kind==='human'&&person.iss===issuer&&person.clientId===p.client_id&&
      person.installation===p.installation_id&&person.project===project_id&&person.local===p.local_project&&
      typeof person.sub==='string'&&person.sub&&typeof person.sid==='string'&&person.sid&&
      Number.isSafeInteger(person.until)&&person.until>Date.now())
  }
  const id=(name,issue,sub)=>JSON.stringify([name,issue,sub])
  // A launch reserves one confirmation for the same person for 30 seconds.
  // The target consumes it after its own OIDC login. Neither a saved URL nor
  // a previous confirmation suffices for a second navigation.
  async function launch(name,issue,person,confirm,active){
    supported(name)
    identity(person,'shnir')
    const record=links.get(issue)
    requireThat(record,'unsupported_operation')
    checkCoordinates(record.source,await confirm())
    identity(person,'shnir')
    need(active()===true)
    const key=id(name,issue,person.sub)
    for(const [k,v] of waiting)if(v.until<=Date.now())waiting.delete(k)
    need(waiting.size<512)
    waiting.set(key,{person:structuredClone(person),confirm,active,until:Math.min(person.until,Date.now()+30000)})
    return products[name].origin+'/linked/'+issue
  }
  function accept(name,issue,reader){
    supported(name)
    const person=structuredClone(reader.person)
    identity(person,name)
    const key=id(name,issue,person.sub),flow=waiting.get(key)
    waiting.delete(key)
    need(flow&&flow.until>Date.now()&&flow.person.sid!==person.sid)
    const {requests,source,channel}=links.get(issue)
    const request=requests[name],v=request.locator
    async function read(){
      if(name==='lode'){
        const {local_project:depot,project_id,...rest}=v
        const row=await reader.revision({depot,...rest})
        await checkEvidenceAtTarget(request,()=>({allowed:true,locator:v,observed:row}))
        need(Number.isSafeInteger(row.size)&&row.size>=0&&typeof row.prefix_base64==='string'&&row.prefix_base64.length<=87384)
        const buf=Buffer.from(row.prefix_base64,'base64')
        need(buf.length===Math.min(row.size,65536)&&buf.toString('base64')===row.prefix_base64)
        return {...v,size:row.size,prefix_base64:row.prefix_base64}
      }
      const {path,size,sha256,...build}=v
      const link={schema_version:1,...build,artifact:{path,size,sha256},channel:structuredClone(channel)}
      // Smelter verifies the attempt, channel assignment, path and actual bytes.
      // Keep package bytes private even on success. Never trust card() as proof
      // of the artifact or follow an updated channel.
      const receipt=await reader.smelter.download(link,()=>{})
      const head=await reader.head(channel.name)
      need(head.event===channel.assignment_id&&head.run===v.run_id&&head.attempt===v.attempt_id&&
        receipt.size===size&&receipt.sha256===sha256)
      await checkEvidenceAtTarget(request,()=>({allowed:true,locator:v,observed:head}))
      return {...v}
    }
    return async()=>{
      const limit=Date.now()+5000
      function current(){
        identity(person,name)
        identity(flow.person,'shnir')
        need(Date.now()<limit&&same(reader.person,person)&&reader.current()===true&&flow.active()===true)
      }
      try{
        current()
        checkCoordinates(source,await flow.confirm())
        current()
        const result=await read()
        checkCoordinates(source,await flow.confirm())
        current()
        // Re-read after the Shnir round trip, including on a warm view.
        need(same(result,await read()))
        current()
        return result
      }catch{need(false)}
    }
  }
  return {launch,accept,has:card=>links.has(card.issue_id)&&links.get(card.issue_id).source.revision===card.revision}
}
