import assert from 'node:assert/strict'
import {spawn,spawnSync} from 'node:child_process'
import {readFileSync,writeFileSync,mkdtempSync,rmSync,readdirSync,existsSync} from 'node:fs'
import {resolve,join,dirname} from 'node:path'
import {createServer} from 'node:https'
import {randomUUID} from 'node:crypto'
import {once} from 'node:events'
import {setTimeout as delay} from 'node:timers/promises'

const win=process.platform==='win32',ext=win?'.exe':''
const root=mkdtempSync(resolve('target/clients-test-')),data=join(root,'tls'),other=join(root,'other')
const bin=resolve('target',process.env.SHNIR_MODE||'debug')
const cli=join(bin,'shnir'+ext),reporter=join(bin,'shnir-reporter'+ext)
const run=(exe,args,status=0)=>{
 const r=spawnSync(exe,args,{encoding:'utf8',timeout:30000,windowsHide:true})
 assert.equal(r.status,status,exe+' '+r.stderr+' '+r.stdout)
 return r.stdout
}
const clients=[
 ['rust',join(bin,'examples/offline'+ext),[]],
 ['cpp',resolve('target/client-cpp',win?'Release':'','shnir-cpp'+ext),[]],
 ['dotnet','dotnet',[resolve('target/dotnet/bin/Example/release/Example.dll')]]
]
const ca=join(data,'cert.pem'),key=join(root,'test.token')
const secret='shn_'+randomUUID()
const queue=join(root,'queue')
let server,mode='faults',attempts=0,accepted=new Set(),first=0
const records=()=>readdirSync(queue,{recursive:true}).filter(s=>s.endsWith('.event')).map(s=>join(queue,s))
try{
 for(const d of [data,other])run(cli,['--data-dir',d,'init'])
 writeFileSync(key,secret)
 server=createServer({key:readFileSync(join(data,'key.pem')),cert:readFileSync(ca)},async(req,res)=>{
   assert.equal(req.headers.authorization,'Bearer '+secret)
   let body=''
   for await(const part of req)body+=part
   const v=JSON.parse(body)
   assert.equal(v.schema_version,1)
   assert.equal(v.build_id,'sample-06')
   assert(!body.includes('private-probe'))
   assert.equal(v.breadcrumbs[0].action,'start')
   attempts++
   if(mode==='reject'){res.writeHead(422);return res.end()}
   if(mode==='deny'||attempts===1){first=Date.now();res.writeHead(429,{'retry-after':'1'});return res.end()}
   if(attempts===2)assert(Date.now()-first>=950)
   accepted.add(v.event_id)
   if(attempts===2){res.destroy();return}
   res.writeHead(200,{'content-type':'application/json'})
   res.end(JSON.stringify({event_id:v.event_id,receipt_id:v.event_id}))
 })
 server.listen(0,'127.0.0.1')
 await once(server,'listening')
 const url='https://127.0.0.1:'+server.address().port
 for(const [name,exe,prefix] of clients){
   attempts=0;mode='faults';accepted=new Set()
   const example=(action,project=name)=>run(exe,[...prefix,queue,project,action])
   const status=(code=0,crt=ca,project=name)=>{
     const out=run(cli,['--ca',crt,'--token-file',key,'doctor','--json','--sdk',queue,'--project',project],code)
     assert(!out.includes(secret))
     return JSON.parse(out)
   }
   function send(wait=0,crt=ca){
     const child=spawn(reporter,['--project',name,'--queue',queue,'--ca',crt,'--token-file',key,'--server',url,'--wait-seconds',String(wait)],{windowsHide:true})
     let s='',err=''
     child.stdout.on('data',b=>s+=b)
     child.stderr.on('data',b=>err+=b)
     return once(child,'close').then(([code])=>{
       assert(!s.includes(secret)&&!err.includes(secret))
       assert([0,6].includes(code),s+err)
       return JSON.parse(s)
     })
   }
   assert.equal(status(1).error.code,'queue_missing')
   example('capture')
   assert.equal(status().queue.pending,10)
   assert.equal(status(1,join(root,'absent')).error.code,'invalid_ca')
   const initial=records().map(p=>JSON.parse(readFileSync(p)).event)
   assert.equal(new Set(initial.map(e=>e.event_id)).size,10)
   for(const event of initial)assert.deepEqual(event.game,{map:'map-003',rhi:'null',gpu:'unknown'})
   if(name==='dotnet')assert(initial.every(v=>v.exception.frames.length>=2&&v.exception.message.includes('ArgumentException')))
   if(name==='rust')assert(initial.some(v=>v.kind==='crash'))
   assert.equal(attempts,0)
   assert.equal((await send(0,join(other,'cert.pem'))).status,'retry_pending')
   assert.equal(attempts,0)
   assert.equal(status().queue.pending,10)
   await delay(550)
   const results=await Promise.all([send(12),send(12)])
   assert(results.some(v=>v.status==='busy'))
   assert(results.some(v=>v.sent===10),JSON.stringify(results))
   assert.equal(accepted.size,10)
   assert.equal(attempts,12)
   assert.equal(status().queue.pending,0)
   example('capture')
   writeFileSync(records()[0],'{')
   mode='reject'
   assert.equal((await send()).rejected,9)
   assert.equal(status().queue.quarantined,10)
   example('capture')
   mode='deny'
   const n=attempts
   const inFlight=send(5)
   for(let i=0;i<60&&attempts===n;i++)await delay(50)
   assert.equal(attempts,n+1)
   example('deny')
   assert.equal((await inFlight).status,'disabled')
   assert.equal(status(1).error.code,'consent_denied')
   assert.equal(status(1).queue.pending,0)
   assert.equal(status(1).queue.quarantined,0)
   assert.equal((await send()).status,'disabled')
   assert.equal(attempts,n+1)
   example('capture')
   const dir=dirname(records()[0])
   for(let i=0;i<1000;i++)writeFileSync(join(dir,(Date.now()-10000)+'-'+i+'.bad'),'invalid')
   example('capture')
   const bounded=status().queue
   assert.equal(bounded.pending+bounded.quarantined,1000)
   assert.equal(bounded.dropped,20)
   example('deny')
   assert.equal(records().length,0)
   console.log(name,process.platform,'10 unique events, competing reporters, TLS, 429, disconnect, quarantine and revocation passed')
 }
 const [,exe,prefix]=clients[0]
 run(exe,[...prefix,queue,'left','capture'])
 run(exe,[...prefix,queue,'right','capture'])
 run(exe,[...prefix,queue,'left','deny'])
 assert.equal(records().length,10)
 assert(records().every(f=>JSON.parse(readFileSync(f)).project==='right'))
 assert(existsSync(key))
 // The same SDKs must also deliver real v1 events to Shnir on a new installation.
 await new Promise(r=>server.close(r))
 server=undefined
 const live=join(root,'live')
 const config=join(root,'deploy.json')
 writeFileSync(config,JSON.stringify({schema_version:1,listen:new URL(url).host,project:'game',owner:'qa'}))
 const command=(...args)=>JSON.parse(run(cli,['--data-dir',live,'--server',url,'--json',...args]))
 const plan=command('deploy','plan','--config',config)
 const result=command('deploy','apply','--config',config,'--approve',plan.plan_id)
 try{
   for(const [language,program,args] of clients){
     run(program,[...args,queue,'game','capture'])
     const sent=JSON.parse(run(reporter,['--project','game','--queue',queue,'--ca',join(live,'cert.pem'),'--token-file',join(live,'ingest.token'),'--server',url]))
     assert.equal(sent.sent,10,language+' '+JSON.stringify(sent))
   }
   let total=0
   for(let i=0;i<80&&total<30;i++){
     await delay(200)
     const issues=command('--token-file',join(live,'agent.token'),'issues','list','game')
     total=issues.items.reduce((sum,v)=>sum+v.count,0)
   }
   assert.equal(total,30)
   const filter=join(root,'cohort.json')
   writeFileSync(filter,JSON.stringify({project_id:'game',source:'client',environment:'game',channel:'qa',build_id:'sample-06'}))
   for(const [language,program,args] of clients){
     for(const kind of ['clean','interrupted','crash'])run(program,[...args,queue,'game',kind])
     const offline=records().map(path=>JSON.parse(readFileSync(path))).filter(v=>v.project==='game').map(v=>v.event)
     assert.equal(offline.length,5)
     assert.equal(new Set(offline.map(v=>v.session_id)).size,3)
     assert(offline.every(v=>v.channel==='qa'&&v.build_id==='sample-06'))
     const sent=JSON.parse(run(reporter,['--project','game','--queue',queue,'--ca',join(live,'cert.pem'),'--token-file',join(live,'ingest.token'),'--server',url]))
     assert.equal(sent.sent,5,language+' '+JSON.stringify(sent))
   }
   const cohort=command('--token-file',join(live,'agent.token'),'op','get_crash_statistics','--input',filter).summary
   assert.deepEqual([cohort.started,cohort.clean,cohort.crashed,cohort.pending,cohort.recommendation],[9,3,3,3,'unknown'])
   console.log('Live Shnir',result.version,'30 events and 9 launches from 3 SDKs')
 }finally{process.kill(result.pid);await delay(400)}
}finally{server?.close();rmSync(root,{recursive:true,maxRetries:5})}
