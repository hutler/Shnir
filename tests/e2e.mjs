// Real HTTPS, two client processes, isolated authority and disposable projects.
import assert from 'node:assert/strict'
import { spawn, execFileSync, spawnSync } from 'node:child_process'
import { readFileSync, writeFileSync, rmSync, existsSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { createHash } from 'node:crypto'

import { once } from 'node:events'
import { setTimeout as sleep } from 'node:timers/promises'
import { createInterface } from 'node:readline'

import {exe,tmp,data,url,keyfile,args,cli,P,api,stop,until,start,srv,tokens,ca,init} from './live.mjs'
let agent
try{
  init()
  assert.notEqual(spawnSync(exe,args(null,'init')).status,0)
  await start()
  const otherAuthority=join(tmp,'another-authority')
  execFileSync(exe,['--data-dir',otherAuthority,'init'],{windowsHide:true})
  const badCert=spawnSync(exe,args('admin','--ca',join(otherAuthority,'cert.pem'),'whoami'),{windowsHide:true,timeout:10000})
  assert.equal(badCert.status,6,'an unrelated certificate must not be trusted')
  assert.equal(spawnSync(exe,args(null,'whoami'),{windowsHide:true}).status,1,'never use admin implicitly')
  assert.notEqual(spawnSync(exe,args(null,'serve','--listen','127.0.0.1:0'),{timeout:4000}).status,0)
  cli('admin','projects','create','tide','Tide')
  cli('admin','projects','create','other','Other')
  for(const [actor,role,...flags] of [['reader','reader'],['operator','operator'],['raw','reader','--raw'],['agent','agent','--owner','qa'],['sender','ingest'],['sender2','ingest']]){
    cli('admin','token','issue','tide',actor,role,'--out',keyfile(actor),...flags)
    tokens[actor]=readFileSync(keyfile(actor),'utf8')
  }
  assert.equal(cli('reader','projects','list').items.length,1)
  const wrongRole=spawnSync(exe,args('reader','projects','create','test','No'),{windowsHide:true})
  assert.equal(wrongRole.status,3)
  assert.equal(JSON.parse(wrongRole.stdout).error.code,'permission_denied')
  await api('reader','/projects/other/issues','GET',null,404)
  await api('sender',P+'/issues','GET',null,403)
  await api('agent',P+'/credentials','POST',{},403)
  console.log('A1: TLS, init, lock, role and project isolation')
  const event=JSON.parse(readFileSync('examples/event.json'))
  const send=(v,code=202)=>api('sender',P+'/events','POST',v,code)
  const batch=Array.from({length:110},(_,i)=>({...event,event_id:'case-'+i,exception:{...event.exception,type:i<100?'InventoryError':'NetworkError'}}))
  const jobs=['sender','sender2'].map((actor,k)=>{
    const child=spawn(process.execPath,['tests/producer.mjs'],{windowsHide:true,stdio:['pipe','inherit','inherit']})
    child.stdin.end(JSON.stringify({url,ca:String(ca),token:tokens[actor],events:batch.slice(k*55,(k+1)*55)}))
    return once(child,'exit').then(([code])=>assert.equal(code,0))
  })
  await Promise.all(jobs)
  await sleep(900)
  const dup=await Promise.all(Array.from({length:20},()=>send(batch[0],200)))
  assert.equal(new Set(dup.map(r=>r.receipt_id)).size,1)
  await send({...batch[0],message:'conflict'},409)
  await stop(srv);await start()
  const items=await until(async()=>{
    const {items}=await api('reader',P+'/issues')
    return items.reduce((s,i)=>s+i.count,0)===110&&items
  })
  assert.deepEqual(items.map(i=>i.count).sort((a,b)=>a-b),[10,100])
  const stats=await api('operator',P+'/stats');assert.equal(stats.repeated,20);assert.equal(stats.accepted,110)
  const pg=await api('reader',P+'/issues?limit=1')
  assert.equal((await api('reader',P+'/issues?limit=1&cursor='+pg.next_cursor)).items.length,1)
  const i=items.find(i=>i.count===100),ep=P+'/issues/'+i.issue_id
  await api('reader',ep,'PATCH',{status:'Open'},403,{'If-Match':String(i.revision)})
  await api('operator',ep,'PATCH',{status:'Resolved',fix_build_id:'fixed'},200,{'If-Match':String(i.revision)})
  await api('operator',ep,'PATCH',{status:'Ignored'},409,{'If-Match':String(i.revision)})
  await api('reader',P+'/issues?limit=1&cursor='+pg.next_cursor,'GET',null,410)
  console.log('A2: 110 events + 20 retries, restart, 2 groups, conflict and stale cursor')
  const log=Buffer.from('QA log')
  const tmpEvent={...event,event_id:'files',message:'token=redactme',tags:{password:'redactme'},attachments:[{kind:'log',file_id:'log',size:log.length,sha256:createHash('sha256').update(log).digest('hex')}]}
  await send(tmpEvent)
  const f=P+'/events/files/attachments/log'
  await api('sender',f,'PUT',Buffer.alloc(log.length),422)
  await api('sender',f,'PUT',log,201);await api('sender',f,'PUT',log)
  await api('admin',f,'GET',null,403)
  await api('agent',f,'GET',null,403)
  assert.deepEqual(await api('raw',f),log)
  await until(async()=> (await api('reader',P+'/events/files')).state==='complete')
  assert(!JSON.stringify(await api('agent',P+'/events/files')).includes('redactme'))
  await api('reader',P+'/events/files/attachments/log','GET',null,403)
  await api('reader',P+'/operations/get_event','POST',{project_id:'other',event_id:'files'},400)
  const ctx={project_id:'tide',event_id:'case-0',issue_id:i.issue_id}
  const rest=await api('agent',P+'/operations/get_context','POST',ctx)
  const input=join(tmp,'context.json');writeFileSync(input,JSON.stringify(ctx))
  assert.deepEqual(cli('agent','op','get_context','--input',input),rest)
  agent=spawn(exe,args('agent','mcp'),{windowsHide:true,stdio:['pipe','pipe','inherit']})
  const lines=createInterface({input:agent.stdout})[Symbol.asyncIterator]()
  let id=0
  async function rpc(method,params={}){
    agent.stdin.write(JSON.stringify({jsonrpc:'2.0',id:++id,method,params})+'\n')
    return JSON.parse((await lines.next()).value)
  }
  assert.equal((await rpc('initialize')).result.serverInfo.name,'shnir')
  assert((await rpc('tools/list')).result.tools.some(t=>t.name==='get_context'))
  assert.deepEqual((await rpc('tools/call',{name:'get_context',arguments:ctx})).result.structuredContent,rest)
  assert((await rpc('tools/call',{name:'delete',arguments:{}})).error)
  cli('admin','token','revoke','tide','agent')
  assert((await rpc('tools/list')).error)
  console.log('A2: attachment integrity and access, HTTP = CLI = MCP, live revocation')
  const expected=JSON.stringify(cli('reader','issues','list','tide').items.map(x=>x.issue_id))
  const browser=spawnSync(process.execPath,['web/test.mjs'],{windowsHide:true,stdio:'inherit',timeout:60000,env:{...process.env,SHNIR_EXPECTED_IDS:expected,SHNIR_URL:url,SHNIR_ADMIN_TOKEN:tokens.admin,SHNIR_READER_TOKEN:tokens.reader,SHNIR_PROJECT_ID:'tide',SHNIR_REVOKE_READER:'1'}})
  assert.equal(browser.status,0)
  cli('admin','projects','archive','tide')
  await send(event,403)
  console.log('A1/A2 live smoke passed')
}finally{
  await stop(agent);await stop(srv)
  if(existsSync(tmp))rmSync(tmp,{recursive:true,maxRetries:5})
}
