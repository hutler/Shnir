// Run one profile per fresh host. Four independent ingest keys, separate HTTPS server process.
import {readFileSync,rmSync,statSync,writeFileSync} from 'node:fs'
import {join} from 'node:path'
import {execFileSync} from 'node:child_process'
import {cpus,totalmem,release} from 'node:os'
import {DatabaseSync} from 'node:sqlite'
import {setTimeout as sleep} from 'node:timers/promises'
import assert from 'node:assert/strict'
import {api,cli,data,exe,init,keyfile,P,srv,start,stop,tmp,tokens} from './live.mjs'

const mode=process.argv[2]||'smoke'
const [rate,seconds]={smoke:[20,8],hour:[20,3600],burst:[100,60],soak:[5,14400]}[mode]
const total=rate*seconds
const dbPath=join(data,'shnir.db')
const size=p=>statSync(p,{throwIfNoEntry:false})?.size||0
const event=JSON.parse(readFileSync('examples/event.json'))
const info={mode,rate,seconds,cpu:cpus()[0].model,cores:cpus().length,ram:totalmem(),os:release(),node:process.version,
  version:execFileSync(exe,['--version'],{encoding:'utf8'}).trim(),samples:[],refusals:{},runners:4}
const now=()=>performance.now()
const p95=values=>values.sort((a,b)=>a-b)[Math.ceil(.95*values.length)-1]
function rss(){
  if(process.platform==='linux')return Number(/^VmRSS:\s+(\d+)/m.exec(readFileSync('/proc/'+srv.pid+'/status','utf8'))[1])*1024
  return Number(execFileSync('pwsh',['-NoProfile','-Command','(Get-Process -Id '+srv.pid+').WorkingSet64'],{windowsHide:true}))
}
function payload(id){
  const v={...event,event_id:id,occurred_at:new Date().toISOString(),message:'',tags:Object.fromEntries(Array.from({length:10},(_,i)=>['k'+i,'a'.repeat(220)]))}
  v.message='x'.repeat(4096-Buffer.byteLength(JSON.stringify(v)))
  const out=Buffer.from(JSON.stringify(v))
  assert.equal(out.length,4096)
  return out
}
let db,monitor
const pending=new Map(),latency=[],cards=[]
const report=()=>writeFileSync('target/a10-'+mode+'.json',JSON.stringify(info,null,2))
try{
  init();await start()
  cli('admin','projects','create','tide','Tide')
  for(let i=0;i<4;i++){
    const actor='load'+i
    cli('admin','token','issue','tide',actor,'ingest','--out',keyfile(actor))
    tokens[actor]=readFileSync(keyfile(actor),'utf8').trim()
  }
  db=new DatabaseSync(dbPath,{readOnly:true})
  db.exec('PRAGMA busy_timeout=3000')
  const complete=db.prepare("SELECT issue FROM events WHERE project='tide' AND id=? AND state='complete'")
  const jobs=db.prepare("SELECT count(*) n FROM jobs")
  const begin=now()
  let sampled=-1
  function measure(){
    for(const [id,t] of pending){
      if(complete.get(id)?.issue){cards.push(now()-t);pending.delete(id)}
    }
    const s=Math.floor((now()-begin)/1000)
    if(s>=sampled+30||sampled<0){
      const metric={s,rss:rss(),db:size(dbPath),wal:size(dbPath+'-wal'),queue:jobs.get().n,accepted:latency.length}
      info.samples.push(metric);sampled=s
      console.log(JSON.stringify(metric));report()
    }
  }
  monitor=setInterval(measure,200)
  async function send(i){
    const id='e-'+i,actor='load'+(i%4),body=payload(id),t=now()
    for(let n=0;n<60;n++){
      const {obj,status}=await api(actor,P+'/events','POST',body,0).catch(()=>({status:0}))
      if(status===202||status===200){
        assert.ok(obj.receipt_id)
        latency.push(now()-t);pending.set(id,t);return
      }
      const code=obj?.error?.code||String(status)
      info.refusals[code]=(info.refusals[code]||0)+1
      assert.ok([0,429,503].includes(status),'unrecoverable '+code)
      await sleep(Math.min(2000,100*(n+1)))
    }
    throw Error('retry budget exceeded')
  }
  const active=new Set()
  for(let i=0;i<total;i++){
    const delay=begin+1000*i/rate-now()
    if(delay>=1)await sleep(delay)
    if(active.size>=256)await Promise.race(active)
    const p=send(i).finally(()=>active.delete(p))
    active.add(p)
  }
  await Promise.all(active)
  info.arrivalSeconds=(now()-begin)/1000
  while((pending.size || jobs.get().n) && now()-begin < (seconds+300)*1000)await sleep(100)
  clearInterval(monitor)
  sampled=-1;measure()
  const balance=()=>({...db.prepare("SELECT count(*) events,count(distinct receipt) receipts,count(issue) grouped FROM events").get(),
    counted:db.prepare("SELECT sum(count) n FROM issues").get().n,jobs:jobs.get().n})
  Object.assign(info,{balance:balance(),accepted:latency.length,cards:cards.length,p95ReceiptMs:p95(latency),
    p95CardMs:p95(cards),drainMs:Math.max(0,now()-begin-seconds*1000),peakRSS:Math.max(...info.samples.map(v=>v.rss))})
  if(mode==='soak'){
    const base=info.samples.findLast(v=>v.s<=7200)
    info.growth=Math.max(...info.samples.filter(v=>v.s>=10800).map(v=>v.rss))/base.rss-1
  }
  await stop(srv);await start()
  info.afterRestart=balance()
  console.log(JSON.stringify({...info,samples:undefined}));report()
  assert.deepEqual(info.balance,{events:total,receipts:total,grouped:total,counted:total,jobs:0})
  assert.deepEqual(info.afterRestart,info.balance)
  assert.equal(info.accepted,total);assert.equal(info.cards,total)
  assert.ok(info.arrivalSeconds<seconds+5 && info.drainMs<=300000)
  if(mode==='hour')assert.ok(info.p95ReceiptMs<=250 && info.p95CardMs<=5000)
  if(mode==='soak')assert.ok(info.peakRSS<=1024**3 && info.growth<=.1)
}finally{
  clearInterval(monitor);db?.close();await stop(srv)
  rmSync(tmp,{recursive:true,force:true})
}
