// Node 24, trusted target host only. No imports from the project or issuer.
// const {accept}=peer({origin,ca,cert,key,name:'lode'})
// const view=await accept(id,person) // after the target's own OIDC login
// await view.confirm(); ... read through target ACL ...; await view.confirm()
// Discard the result on any error or if the local session changed.
import {request} from 'node:https'
import {createHash} from 'node:crypto'
import {isDeepStrictEqual as same} from 'node:util'

const reject=()=>Object.assign(Error('denied'),{code:'denied'})
function check(ok){if(!ok)throw reject()}
function exact(obj,keys){
  check(obj&&Object.getPrototypeOf(obj)===Object.prototype&&same(Object.keys(obj).sort(),keys.split(' ').sort()))
}
const opaque=s=>typeof s==='string'&&/^[a-f0-9]{32}$/.test(s)
const hash=s=>typeof s==='string'&&/^[a-f0-9]{64}$/.test(s)
const uuid=s=>typeof s==='string'&&/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(s)&&/[1-9a-f]/.test(s)
const positive=n=>Number.isSafeInteger(n)&&n>0
const relative=s=>typeof s==='string'&&s.length<=1024&&
  s.split('/').every(part=>part&&!/[. ]$/.test(part)&&!/[\\:*?"<>|#%\x00-\x1f\x7f-\x9f]/.test(part))

function identity(person){
  const {kind,iss,sub,sid,until,installation,clientId,project,local}=person
  check(kind==='human'&&positive(until)&&until>Date.now())
  for(const s of [iss,sub,sid,installation,clientId,project,local]){
    check(typeof s==='string'&&s.length>0&&s.length<=512&&!/[\x00-\x20]/.test(s))
  }
  return {kind,iss,sub,sid_hash:createHash('sha256').update(sid).digest('hex'),
    until,installation,clientId,project,local}
}
function verify(result,name,p){
  const source=name==='lode'
  exact(result,source?'v id locator':'v id locator channel')
  const {locator:m,channel:c}=result
  exact(m,'installation_id project_id local_project path '+(source?'branch depot_id revision object_id':
    'pipeline_id run_id attempt_id size sha256'))
  check(m.installation_id===p.installation&&m.project_id===p.project&&m.local_project===p.local&&relative(m.path))
  if(source){
    check(positive(m.depot_id)&&positive(m.revision)&&hash(m.object_id)&&relative(m.branch))
  }else{
    exact(c,'name assignment_id')
    check(['qa','release-candidate'].includes(c.name)&&uuid(c.assignment_id)&&
      [m.pipeline_id,m.run_id,m.attempt_id].every(uuid)&&hash(m.sha256)&&Number.isSafeInteger(m.size)&&m.size>=0)
  }
}

export function peer({origin,ca,cert,key,name}){
  check(typeof origin==='string'&&/^https:\/\/[a-zA-Z0-9.-]+(:[0-9]+)?$/.test(origin)&&
    new URL(origin).origin===origin&&new URL(origin).port!=='0')
  check(['lode','smelter'].includes(name)&&[ca,cert,key].every(b=>Buffer.isBuffer(b)&&b.length))
  const tls={ca:Buffer.from(ca),cert:Buffer.from(cert),key:Buffer.from(key),
    minVersion:'TLSv1.3',rejectUnauthorized:true,agent:false}
  async function send(action,id,p){
    const body=Buffer.from(JSON.stringify({v:1,action,id,name,person:p}))
    const response=await new Promise((ok,fail)=>{
      const req=request(origin+'/v1/navigation',{...tls,method:'POST',signal:AbortSignal.timeout(4500),
        headers:{'content-type':'application/json','content-length':body.length}},ok)
      req.on('error',fail)
      req.end(body)
    })
    if(response.statusCode!==200||response.headers['cache-control']!=='no-store'||
      response.headers['content-type']!=='application/json'){
      response.destroy()
      throw reject()
    }
    const chunks=[]
    let size=0
    for await(const part of response){
      size+=part.length
      check(size<=16384)
      chunks.push(part)
    }
    const result=JSON.parse(Buffer.concat(chunks).toString('utf8'))
    check(result.v===1&&result.id===id&&Date.now()<p.until)
    return result
  }
  async function accept(id,person){
    try{
      check(opaque(id))
      const p=identity(person)
      const result=await send('accept',id,p)
      verify(result,name,p)
      let active=true
      async function confirm(){
        try{
          check(active&&Date.now()<p.until)
          const reply=await send('confirm',id,p)
          exact(reply,'v id ok')
          check(reply.ok===true&&active)
          return true
        }catch{active=false;throw reject()}
      }
      return Object.freeze({locator:Object.freeze(result.locator),
        ...(result.channel?{channel:Object.freeze(result.channel)}:{}),confirm})
    }catch{throw reject()}
  }
  return Object.freeze({accept})
}
