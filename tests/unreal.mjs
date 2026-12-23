// Synthetic CR1 covers CI. --native runs only with our own locally packaged UE Probe.
import {spawn,spawnSync} from 'node:child_process'
import {createServer} from 'node:http'
import {request} from 'node:https'
import {deflateSync} from 'node:zlib'
import {once} from 'node:events'
import {setTimeout as delay} from 'node:timers/promises'
import {createInterface} from 'node:readline'
import {resolve,join} from 'node:path'
import {mkdtempSync,readFileSync,rmSync,statSync,writeFileSync,createReadStream,readdirSync} from 'node:fs'
import {createHash} from 'node:crypto'
import assert from 'node:assert/strict'
const native=process.argv.includes('--native')
const launches=native&&process.argv.includes('--sessions')
let telemetry
const root=mkdtempSync(resolve('target/qa-ue-'))
const binary=resolve(process.env.SHNIR_EXE||'target/debug/shnir'+(process.platform==='win32'?'.exe':''))
const socket=createServer().listen(0,'127.0.0.1')
await once(socket,'listening')
const host='127.0.0.1:'+socket.address().port
await new Promise(r=>socket.close(r))
const url='https://'+host
const data=join(root,'state')
let server,agent,proxy,ca
const args=(a,...cmd)=>['--json','--data-dir',data,'--server',url,...(a?['--token-file',join(data,a+'.token')]:[]),...cmd]
function cli(a,...cmd){
 const r=spawnSync(binary,args(a,...cmd),{windowsHide:true,encoding:'utf8',timeout:180000})
 assert.equal(r.status,0,cmd[0]+' '+r.stderr+' '+r.stdout)
 return JSON.parse(r.stdout)
}
async function stop(c){if(c&&c.exitCode===null&&!c.signalCode){const done=once(c,'exit');c.kill();await done}}
async function until(fn){
 for(let i=0;i<240;i++){const value=await fn();if(value)return value;await delay(250)}
 throw Error('Timed out waiting for '+fn)
}
function upload(payload,project='probe',token=telemetry){
 return new Promise((ok,fail)=>{
   const req=request(url+'/api/v1/ue/'+project+'?UserID=private-probe',{ca,agent:false,method:'POST',
    headers:{...token?{authorization:'Bearer '+token}:{},'content-type':'application/octet-stream','content-length':payload.length}},res=>{
    let s='';res.on('data',b=>s+=b);res.on('end',()=>ok({status:res.statusCode,...JSON.parse(s)}))
   })
   req.setTimeout(30000,()=>req.destroy(Error('timeout')))
   req.on('error',fail);req.end(payload)
 })
}
function make(kind,num,version='5.8.4-58902052+++UE5+Release-5.8',prefix='',name='CrashContext.runtime-xml'){
 const id='UECC-Windows-'+String(num).padStart(32,'0')+'_0000'
 const game='<ShnirGame_gpu>nvidia-rtx40</ShnirGame_gpu><ShnirGame_driver>C:/private-probe/serial</ShnirGame_driver><ShnirGame_serial>private-probe</ShnirGame_serial><ShnirGame_ram>16-31</ShnirGame_ram>'
 const xml=Buffer.from(prefix+'<FGenericCrashContext><RuntimeProperties><CrashGUID>'+id+'</CrashGUID><CrashType>'+kind+'</CrashType><EngineVersion>'+version+'</EngineVersion><UserDescription>private-probe run a command</UserDescription><UserName>private-probe</UserName></RuntimeProperties><GameData>'+game+'<ShnirMap>Entry</ShnirMap><ShnirBuildId>probe-584</ShnirBuildId><ShnirSessionId>'+String(num).padStart(32,'0')+'</ShnirSessionId><ShnirChannel>qa</ShnirChannel><Other>private-probe</Other></GameData></FGenericCrashContext>')
 const n=i=>{const b=Buffer.alloc(4);b.writeUInt32LE(i);return b}
 const field=s=>{const b=Buffer.alloc(260);b.write(s);return Buffer.concat([n(260),b])}
 const log=Buffer.from('LogGame: Warning: private-probe\nLogGame: Error: private-probe')
 const optional=kind==='Ensure'?[]:[n(1),field('Game.log'),n(log.length),log]
 const raw=Buffer.concat([Buffer.from('CR1'),field(id),field(id+'.uecrash'),n(0),n(optional.length?2:1),n(0),field(name),n(xml.length),xml,...optional])
 raw.writeUInt32LE(raw.length,531)
 return deflateSync(raw)
}
const events=[]
try{
 cli(null,'init')
 ca=readFileSync(join(data,'cert.pem'))
 server=spawn(binary,args(null,'serve','--listen',host,'--ue-project','probe'),{windowsHide:true,stdio:'inherit'})
 await until(()=>{try{return cli('admin','whoami')}catch{return false}})
 cli('admin','projects','create','probe','Probe')
 for(const role of ['operator','publisher','agent']){
  cli('admin','token','issue','probe',role,role,'--out',join(data,role+'.token'),...role==='agent'?['--owner','qa']:[])
 }
 const expected=launches?['Crash']:['Crash','Assert','Ensure']
 const tokenFile=join(data,'host.token')
 cli('admin','token','issue','probe','host','ingest','--trusted-sessions','--out',tokenFile)
 const hostKey=readFileSync(tokenFile,'utf8').trim()
 if(launches)telemetry=hostKey
 const staged=resolve('target/ue/Saved/StagedBuilds/Windows')
 const image=join(staged,'Probe/Binaries/Win64/Probe.exe')
 const pdb=resolve('target/ue/Binaries/Win64/Probe.pdb')
 if(native){
   const info=cli(null,'symbols','inspect',image)
   assert.equal(info.kind,'image')
   const h=createHash('sha256')
   for await(const b of createReadStream(image))h.update(b)
   const file=join(root,'build.json')
   writeFileSync(file,JSON.stringify({schema_version:1,build_id:'probe-584',release:'probe',platform:'windows-x64',
    package:{name:'Probe.exe',size:statSync(image).size,sha256:h.digest('hex')},
    modules:[{name:'Probe.exe',pdb_guid:info.guid,pdb_age:info.age}]}))
   cli('publisher','builds','register','probe',file)
   cli('publisher','symbols','upload','probe','probe-584',image)
   proxy=createServer(async(req,res)=>{
    if(req.url.split('?')[0]!=='/ue/test'||req.method!=='POST'){res.writeHead(404);res.end();return}
    const parts=[]
    let size=0
    for await(const b of req){size+=b.length;if(size>80<<20){req.destroy();return}parts.push(b)}
    const payload=Buffer.concat(parts)
    const result=await upload(payload)
    res.writeHead(result.status);res.end('{}')
    events.push({payload,result})
   })
   proxy.listen(17894,'127.0.0.1')
   await once(proxy,'listening')
 }else{
   const first=make('Crash',1)
   assert.equal((await upload(first,'off')).status,404)
   assert.equal((await upload(make('Crash',1,'x',' '.repeat(2<<20)))).status,413)
   for(const body of [first.subarray(0,-2),make('Crash',1,'x','<!DOCTYPE x [<!ENTITY z SYSTEM "file:///unused">]>'),make('Crash',1,'x','','../bad'),deflateSync(Buffer.from('CR0'))]){
     assert.equal((await upload(body)).status,422)
   }
   await delay(1100) // refill the per-project report budget
 }
 for(const [index,kind] of expected.entries()){
   if(native){
    if(launches){
      for(let n=0;n<9;n++){
        const clean=spawn(image,['-TestLaunch','-unattended','-NoAnalytics','-NoSound','-nullrhi','-NoSplash','-UserDir='+join(root,kind)],{cwd:root,windowsHide:true,stdio:'ignore',timeout:45000})
        assert.equal((await once(clean,'exit'))[0],0)
      }
    }
    const game=spawn(image,[...launches?['-TestLaunch']:[],'-unattended','-NoAnalytics','-NoSound','-nullrhi','-NoSplash','-UserDir='+join(root,kind),'-Test'+kind],{cwd:root,windowsHide:true,stdio:'ignore',timeout:60000})
    const [exit]=await once(game,'exit')
    assert.equal(exit===0,kind==='Ensure')
    await until(()=>events.length>index)
   }else{
    const payload=make(kind,index+1,index===1?'future':undefined)
    events.push({payload,result:await upload(payload)})
   }
   const {payload,result}=events[index]
   assert.equal(result.status,200,JSON.stringify(result))
   assert.equal((await upload(payload)).receipt_id,result.receipt_id)
   console.log(kind,payload.length,'bytes, repeated receipt matched')
 }
 const read=e=>cli('operator','events','show','probe',e)
 await until(()=>events.every(({result})=>read(result.event_id).issue_id))
 if(native){
   const first=events[0].result.event_id
   await until(()=>events.every(({result})=>read(result.event_id).trace?.status==='partial'))
   const versions=events.map(({result})=>read(result.event_id).trace.version)
   cli('publisher','symbols','upload','probe','probe-584',pdb)
   let attempt=0
   await until(()=>{
     const tr=read(first).trace
     if(attempt++%40===0)console.log('After PDB upload',tr?.status,tr?.version,tr?.reason)
     return tr?.frames.some(f=>f.project&&f.quality==='line'&&f.file==='Probe.cpp'&&f.line===12)
   })
   // An identical trace keeps its version when no project frame survived capture.
   await until(()=>events.every(({result},i)=>{
     const tr=read(result.event_id).trace
     return tr.version>versions[i] || (i>0 && tr.reason==='project_frame_missing')
   }))
 }
 agent=spawn(binary,args('agent','mcp'),{windowsHide:true,stdio:['pipe','pipe','inherit']})
 const lines=createInterface({input:agent.stdout})[Symbol.asyncIterator]()
 let id=0
 async function rpc(method,params={}){
   agent.stdin.write(JSON.stringify({jsonrpc:'2.0',id:++id,method,params})+'\n')
   const response=JSON.parse((await lines.next()).value)
   assert(!response.error&&!response.result.isError)
   return response.result.structuredContent
 }
 await rpc('initialize')
 for(const [idx,{result}] of events.entries()){
    const item=read(result.event_id)
    assert.equal(item.kind,expected[idx].toLowerCase())
    const ctx=await rpc('tools/call',{name:'get_context',arguments:{project_id:'probe',issue_id:item.issue_id,event_id:item.event_id}})
    const ue=ctx.facts.find(f=>f.source==='unreal').value
    assert.equal(ue.classification,item.kind)
    assert.equal(ue.map,'Entry')
    assert.deepEqual(ctx.facts.find(f=>f.source==='game').value,item.game)
    if(launches)assert.deepEqual(item.game,{map:'Entry',rhi:'null',gpu:'unknown'})
    if(!native){
      assert.deepEqual(item.game,{map:'Entry',gpu:'nvidia-rtx40',driver:'unknown',ram:'16-31'})
      assert.equal(item.source,'client')
      assert.equal(item.session_id,String(idx+1).padStart(32,'0'))
      assert.equal(item.channel,'qa')
      if(idx===1)assert(ctx.missing.includes('ue_version_unverified'))
      assert(ctx.missing.includes('build_unregistered'))
      assert.equal(ue.log_levels,idx===2?null:'Warning,Error')
    }
    assert.doesNotMatch(JSON.stringify({item,ctx}),/private-probe|UserDescription|CrashContext|UserID|<GameData>|shn_[a-f0-9]{32}/i)
    console.log(item.kind,ue.compatibility,item.trace?.status,item.trace?.frames?.filter(f=>f.project).map(f=>[f.file,f.line]).slice(0,5))
 }
 assert.equal(cli('operator','issues','list','probe').items.reduce((s,i)=>s+i.count,0),expected.length)
 if(!native){
   // A copied session ID sent through the public Crash Reporter cannot affect trusted QA.
   const sid='1'.repeat(32)
   const start={schema_version:1,event_id:'s1',session_id:sid,occurred_at:'2026-01-01T00:00:00Z',kind:'session_start',severity:'info',environment:'game',build_id:'probe-584',channel:'qa'}
   const post=event=>new Promise((ok,fail)=>{
    const req=request(url+'/api/v1/projects/probe/events',{ca,method:'POST',headers:{authorization:'Bearer '+hostKey,'content-type':'application/json'}},res=>{res.resume();ok(res.statusCode)})
    req.on('error',fail);req.end(JSON.stringify(event))
   })
   assert.equal(await post(start),202)
   const stats=()=>cli('operator','qa','probe','probe-584','--channel','qa').summary
   const payload=make('Crash',sid)
   await delay(1100)
   assert.equal((await upload(payload,'probe','invalid')).status,401)
   assert.equal((await upload(payload)).status,200)
   assert.equal(stats().crashed,0)
   const valid=make('Crash','2'.repeat(32))
   const accepted=await upload(valid,'probe',hostKey)
   assert.equal(accepted.status,200)
   assert.equal(stats().crashed,0)
   assert.equal(await post({...start,event_id:'s2',session_id:'2'.repeat(32)}),202)
   assert.equal(stats().crashed,1)
   await delay(500)
   assert.equal((await upload(valid,'probe',hostKey)).receipt_id,accepted.receipt_id)
   assert.equal(stats().crashed,1)
   cli('admin','token','revoke','probe','host')
   assert.equal((await upload(valid,'probe',hostKey)).status,401)
   console.log('UE trusted relay, public isolation, late start, replay and revocation passed')
 }
 if(launches){
    const folder=join(root,'Crash')
    const files=readdirSync(folder,{recursive:true}).filter(s=>s.endsWith('.event'))
    const records=files.map(f=>JSON.parse(readFileSync(join(folder,f))).event)
    assert.equal(records.length,19)
    const starts=records.filter(e=>e.kind==='session_start')
    assert.equal(new Set(starts.map(e=>e.session_id)).size,10)
    const crash=read(events[0].result.event_id)
    assert.equal(crash.source,'trusted')
    assert(starts.some(e=>e.session_id===crash.session_id))
    const stats=()=>cli('operator','qa','probe','probe-584','--channel','qa').summary
    assert.equal(stats().started,0)
    const queue=resolve(folder,files[0],'../..')
    const reporter=resolve(process.env.SHNIR_REPORTER||'target/debug/shnir-reporter.exe')
    const send=()=>spawnSync(reporter,['--project','probe','--queue',queue,'--ca',join(data,'cert.pem'),'--token-file',tokenFile,'--server',url],{windowsHide:true,encoding:'utf8',timeout:30000})
    const sent=send()
    assert.equal(sent.status,0,sent.stderr)
    await until(()=>stats().started===10)
    const m=stats()
    assert.deepEqual([m.started,m.clean,m.crashed,m.coverage,m.stability,m.recommendation],[10,9,1,100,90,'unknown'])
    assert.equal((await upload(events[0].payload)).receipt_id,events[0].result.receipt_id)
    assert.deepEqual(stats(),m)
    console.log('Win64 sessions: 10 launches / 9 clean / 1 native crash, 100% coverage, unknown QA, no duplicates')
 }
 if(native&&process.argv.includes('--plugin')){
   const session=join(root,'Plugin')
   const game=async(...extra)=>{
     const child=spawn(image,['-unattended','-NoAnalytics','-NoSound','-nullrhi','-NoSplash','-UserDir='+session,'-TestSdk',...extra],{cwd:root,windowsHide:true,stdio:'ignore',timeout:30000})
     assert.equal((await once(child,'exit'))[0],0)
   }
   const records=()=>readdirSync(session,{recursive:true}).filter(s=>s.endsWith('.event')).map(s=>JSON.parse(readFileSync(join(session,s))).event)
   await game()
   assert.deepEqual(records().filter(e=>e.exception).map(e=>e.exception.type).sort(),['BlueprintError','NativeError'])
   assert.equal(records().length,4)
   assert.equal(new Set(records().map(e=>e.session_id)).size,1)
   for(const event of records()){
     if(event.kind==='session_start')assert(!event.game)
     else assert.deepEqual(event.game,{map:'Entry',gpu:'unknown',rhi:'null',content:'v042'})
   }
   assert.doesNotMatch(JSON.stringify(records()),/serial-1234567/)
   assert(records().filter(e=>e.exception).every(e=>e.tags.scene==='qa'&&e.tags.map==='Entry'&&e.breadcrumbs.at(-1).action==='begin'))
   await game('-NoConsent')
   assert.equal(records().length,0)
   assert.equal(events.length,expected.length)
   console.log('ShnirUE C++ + Blueprint, consent off, native reporter passed')
 }
 console.log('UE acceptance subset passed')
}finally{
 proxy?.close()
 await stop(agent);await stop(server)
 rmSync(root,{recursive:true,maxRetries:5})
}
