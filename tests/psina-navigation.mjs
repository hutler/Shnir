import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {randomUUID} from 'node:crypto'
import {navigation} from '../suite/navigation.mjs'
import {validate} from '../suite/profile.mjs'

const read=name=>JSON.parse(readFileSync(new URL('../examples/'+name+'.json',import.meta.url)))
const suite=read('suite'),profile=read('psina')
profile.installations.find(i=>i.product==='shnir').capabilities=['detail.read']
const {products,issuer,project_id}=validate(suite,profile)
const coords=({installation_id,local_project})=>({installation_id,local_project,project_id})
const issue='1'.repeat(32),card={...coords(products.shnir),issue_id:issue,revision:1}
const lode={...coords(products.lode),depot_id:17,branch:'main',revision:2,path:'a.txt',object_id:'a'.repeat(64)}
const smelter={...coords(products.smelter),pipeline_id:randomUUID(),attempt_id:randomUUID(),
  run_id:randomUUID(),path:'build/game.bin',size:8,sha256:'b'.repeat(64)}
const channel={name:'qa',assignment_id:randomUUID()}
const record={...card,lode,smelter,channel}
const nav=navigation(suite,profile,[record])
assert.ok(nav.has(card)&&!nav.has({...card,revision:2}))
const person=p=>({iss:issuer,kind:'human',sub:'alice',sid:randomUUID(),clientId:p.client_id,
  installation:p.installation_id,project:project_id,local:p.local_project,until:Date.now()+60000})
const owner=person(products.shnir),target=person(products.lode)
let current=true,after=()=>{},reads=0,source=card
const open=()=>nav.launch('lode',issue,owner,async()=>source,()=>current)
const reader={person:target,current:()=>true,revision:async pin=>{
  reads++
  after()
  return {...pin,size:1,prefix_base64:'YQ=='}
}}
const accept=r=>nav.accept('lode',issue,r)
const denied={code:'denied'}
assert.throws(()=>accept(reader),denied)
assert.equal(await open(),products.lode.origin+'/linked/'+issue)
for(const patch of [{iss:'other'},{sub:'bob'},{clientId:owner.clientId},{kind:'agent'},{kind:'service'},
  {installation:'other'},{project:'other'},{until:0}]){
  assert.throws(()=>accept({...reader,person:{...target,...patch}}),denied)
}
assert.equal(reads,0)
const live=accept(reader)
assert.throws(()=>accept(reader),denied)
assert.equal((await live()).revision,2)
assert.equal(reads,2)
source={...card,revision:2}
await assert.rejects(live(),denied)
assert.equal(reads,2)
source=card
after=()=>{if(reads===4)current=false}
await assert.rejects(live(),denied)
current=true
await open()
const wrong=accept({...reader,revision:async pin=>({...pin,depot_id:18,size:1,prefix_base64:'YQ=='})})
await assert.rejects(wrong(),denied)
await nav.launch('smelter',issue,owner,async()=>card,()=>true)
const moved=nav.accept('smelter',issue,{person:person(products.smelter),current:()=>true,
  smelter:{download:async()=>smelter},head:async()=>({...smelter,event:randomUUID(),
    run:smelter.run_id,attempt:smelter.attempt_id})})
await assert.rejects(moved(),denied)
console.log('PASS isolated client and user, one-use navigation, changed card, logout in flight, depot and channel replacement')
