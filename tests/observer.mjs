import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {readFileSync,readdirSync,rmSync} from 'node:fs'
import {join} from 'node:path'
import {tmp,keyfile,cli,P,api,stop,until,start,srv,tokens,init} from './live.mjs'

const queue=join(tmp,'queue'), stall=process.argv.includes('--stall')
try{
  execFileSync('cargo',['run','--locked','--quiet','-p','shnir-sdk','--example','observer','--',queue,...stall?['--stall']:[]],
    {windowsHide:true,stdio:'inherit',timeout:240000})
  const records=readdirSync(queue,{recursive:true}).filter(s=>s.endsWith('.event'))
    .map(f=>JSON.parse(readFileSync(join(queue,f))).event)
  const events=kind=>records.filter(e=>e.kind===kind)
  assert.equal(events('session_start').length,1)
  assert.equal(events('session_end').length,1)
  assert.equal(events('crash').length,0)
  assert.equal(events('hang').length,Number(stall))
  assert.equal(events('recovered').length,Number(stall))
  const windows=events('performance')
  const first=windows.find(e=>e.performance.index===0)
  assert(first && first.performance.origin==='session')
  assert.equal(first.performance.peak_ram_mib,256)
  assert.equal(first.performance.peak_vram_mib,null)
  assert.equal(first.performance.bins[3],95)
  assert.equal(first.performance.bins[4],5)
  if(stall){
    assert.equal(events('hang')[0].episode_id,events('recovered')[0].episode_id)
    assert(windows.length>=13)
  }
  init()
  await start()
  cli('admin','projects','create','tide','Tide')
  cli('admin','token','issue','tide','sender','ingest','--trusted-sessions','--out',keyfile('sender'))
  tokens.sender=readFileSync(keyfile('sender'),'utf8')
  const send=(event,status=202)=>api('sender',P+'/events','POST',event,status)
  for(const event of records)await send(event)
  await send({...first,event_id:'bad',performance:{...first.performance,bins:[12]}},400)
  await send({...first,event_id:'bad',performance:{...first.performance,origin:'server'}},400)
  await send({...first,event_id:'ciwindow',performance:{...first.performance,origin:'ci'}},202)
  await send(first,200)
  await until(async()=> (await api('admin',P+'/stats')).jobs===0)
  const results=cli('admin','issues','list','tide').items
  assert.equal(results.length,Number(stall))
  if(stall){
    assert.equal(results[0].kind,'hang')
    assert.equal(results[0].count,1)
    const empty=windows.find(e=>e.performance.index===1)
    assert.equal((await api('admin',P+'/events/'+empty.event_id)).frame_summary.p95,null)
  }
  const report=await api('admin',P+'/events/'+first.event_id)
  assert.equal(report.source,'trusted')
  assert.deepEqual(report.frame_summary.p95,{above_ms:12,through_ms:16})
  assert.deepEqual(report.frame_summary.p99,{above_ms:16,through_ms:17})
  assert.deepEqual(cli('admin','events','show','tide',first.event_id),report)
  await api('admin',P+'/events/'+first.event_id+'/reprocess','POST',{},409)
  console.log('Offline observer passed',windows.length,'windows,',results.length,'hang episodes, no crashes')
}finally{
  await stop(srv)
  rmSync(tmp,{recursive:true,maxRetries:5})
}
