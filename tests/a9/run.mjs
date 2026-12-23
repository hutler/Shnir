import {execFileSync} from 'node:child_process'
import {join,resolve} from 'node:path'
import {mkdtempSync,existsSync,writeFileSync,readdirSync,readFileSync} from 'node:fs'
import assert from 'node:assert/strict'
const dir=mkdtempSync(resolve('target/a9/run-'))
console.log(dir)
const runs=[]
for(let i=0;i<5;i++){
 for(const mode of ['control','instrumented']){
  const queue=join(dir,mode+i)
  const metrics=JSON.parse(execFileSync(resolve('target/a9/Release',mode+'.exe'),[queue,'30','120'],{windowsHide:true,timeout:195000}))
  const item={mode,run:i,...metrics}
  console.log(item)
  runs.push(item)
  writeFileSync(join(dir,'runs.json'),JSON.stringify(runs,null,2))
  if(mode==='control')assert.ok(!existsSync(queue))
  if(mode==='instrumented'){
   const events=readdirSync(queue,{recursive:true}).filter(n=>n.endsWith('.event')).map(n=>JSON.parse(readFileSync(join(queue,n))).event)
   const windows=events.filter(e=>e.kind==='performance')
   assert.ok(windows.length>=14)
   assert.equal(new Set(windows.map(e=>e.performance.index)).size,windows.length)
   assert.ok(windows.every(e=>e.performance.duration_ms===10000 && e.performance.bins.reduce((a,b)=>a+b)>0))
   assert.ok(events.every(e=>e.game.rhi==='dx11' && e.game.map==='map-003'))
   assert.equal(events.filter(e=>e.kind==='session_start').length,1)
   assert.ok(events.some(e=>e.kind==='session_end'))
   assert.ok(!events.some(e=>['hang','crash'].includes(e.kind)))
  }
 }
}
assert.equal(new Set(runs.map(r=>r.adapter+r.driver)).size,1)
const values=(mode,k)=>runs.filter(r=>r.mode===mode).map(r=>r[k]).sort((a,b)=>a-b)
const control=values('control','frame_p95_us'), sdk=values('instrumented','frame_p95_us')
const spread=control[4]/control[0]-1, growth=sdk[2]/control[2]-1
const extra=values('instrumented','peak_bytes')[4]-values('control','peak_bytes')[0]
const result={resolution:'1280x720',seed:17,cap_hz:60,warmup_s:30,measured_s:120,spread,growth,extra}
writeFileSync(join(dir,'summary.json'),JSON.stringify(result,null,2))
console.log(result)
assert.ok(spread<=0.03 && growth<=0.03 && extra<=32*1024*1024)
