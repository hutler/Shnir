// Real exported files only. Run tests/tide.mjs first.
import assert from 'node:assert/strict'
import {spawn,spawnSync} from 'node:child_process'
import {readFileSync,writeFileSync,mkdtempSync,rmSync,existsSync,cpSync} from 'node:fs'
import {resolve,join} from 'node:path'
import {createServer} from 'node:net'
import {once} from 'node:events'
import {setTimeout as sleep} from 'node:timers/promises'
import {createInterface} from 'node:readline'
import {chromium} from '../web/node_modules/playwright-core/index.mjs'

const pin=process.env.SHNIR_TEST_SMELTER_PIN||'07dbdd9e70b7c878449f2b42f512ecac442b3bee'
const exe=resolve(process.env.SHNIR_EXE||'target/debug/shnir.exe')
const suite=process.env.SHNIR_TEST_LODE==='1'
const root=resolve(suite?(process.env.SHNIR_SUITE_ROUND==='2'?'target/suite-again':'target/suite'):'target/tide')
const tmp=mkdtempSync(resolve('target/a4-')),data=join(tmp,'data')
const reserve=createServer().listen(0,'127.0.0.1')
await once(reserve,'listening')
const host='127.0.0.1:'+reserve.address().port,url='https://'+host
reserve.close()
const key=a=>a==='admin'?join(data,'admin.token'):join(tmp,a+'.token')
const args=(a,...cmd)=>['--data-dir',data,'--server',url,'--json',...a?['--token-file',key(a)]:[],...cmd]
const opts={windowsHide:true,encoding:'utf8',timeout:90000}
const run=(a,...cmd)=>spawnSync(exe,args(a,...cmd),opts)
function cli(a,...cmd){
 const r=run(a,...cmd)
 assert.equal(r.status,0,cmd.join(' ')+' '+r.stderr+' '+r.stdout)
 return JSON.parse(r.stdout)
}
let server,agent,browser
async function stop(c){if(c&&c.exitCode===null&&!c.signalCode){const done=once(c,'exit');c.kill();await done}}
async function until(fn){
 let value
 for(let i=0;i<120;i++){value=fn();if(value)return value;await sleep(150)}
 throw Error('timeout '+fn)
}
async function start(){
 server=spawn(exe,args(null,'serve','--listen',host),{windowsHide:true,stdio:'inherit',env:{...process.env,SHNIR_SMELTER_INSTANCE:'lab',SHNIR_SMELTER_HOST:'ci.example.org'}})
 await until(()=>run('admin','whoami').status===0)
}
const profile=join(tmp,'profile.json')
const mapping=JSON.parse(readFileSync('examples/suite.json'))
mapping.shnir.origin=url
// Loopback Smelter fixture uses an ephemeral HTTP depot. Omit production TLS mapping.
delete mapping.lode
writeFileSync(profile,JSON.stringify(mapping))
const imported=(dir)=>['import','smelter','tide',join(root,dir),...suite?['--profile',profile]:['--instance','lab'],'--source-commit',pin]
const upload=(id,path)=>['symbols','upload','tide',id,join(root,path)]
const trace=id=>cli('reader','stacktrace','tide',id)
const issues=()=>cli('reader','issues','list','tide').items
const event=id=>cli('reader','events','show','tide',id)
try{
 cli(null,'init');await start()
 cli('admin','projects','create','tide','Tide')
 for(const role of ['reader','operator','agent','publisher']){
  cli('admin','token','issue','tide',role,role,'--out',key(role),...role==='agent'?['--owner','qa']:[])
 }
 if(suite){
   const mismatch=JSON.parse(readFileSync('examples/suite.json'))
   writeFileSync(profile,JSON.stringify({...mapping,lode:mismatch.lode}))
   const rejected=run('publisher',...imported('one'))
   assert.notEqual(rejected.status,0)
   assert.equal(JSON.parse(rejected.stdout).error.code,'lode_source_mismatch')
   writeFileSync(profile,JSON.stringify(mapping))
 }
 const one=cli('publisher',...imported('one'))
 const {event_id:e,build_id:b}=one
 console.log('import',one)
 await until(()=>!['pending','dump_pending'].includes(trace(e).status))
 const before=trace(e)
 console.log('missing',before.status,before.reason,before.frames.find(f=>f.project))
 assert.equal(before.status,'partial')
 assert(!before.frames.some(f=>f.line))
 assert.equal(issues()[0].count,1)
 const original=event(e).build
 const input=join(tmp,'before.json')
 writeFileSync(input,JSON.stringify({project_id:'tide',issue_id:issues()[0].issue_id}))
 const partialContext=cli('agent','op','get_context','--input',input)
 assert(partialContext.missing.includes('symbols_missing'))
 const wrong=run('publisher',...upload(b,'other/scene.pdb'))
 assert.equal(JSON.parse(wrong.stdout).error.code,'symbols_mismatch')
 assert.equal(run('reader',...upload(b,'scene.pdb')).status,3)
 assert(!trace(e).frames.some(f=>f.line))
 cli('publisher',...upload(b,'scene.pdb'))
 await until(()=>trace(e).version>before.version)
 const after=trace(e)
 console.log('exact',after.status,after.reason,after.exception_code,after.frames.find(f=>f.project))
 assert.equal(after.status,'complete')
 const completeContext=cli('agent','op','get_context','--input',input)
 assert.notEqual(completeContext.snapshot_id,partialContext.snapshot_id)
 assert(!completeContext.missing.includes('symbols_missing'))
 assert.match(after.exception_code,/c000001d/i)
 assert.equal(after.frames.find(f=>f.project).line,100)
 assert.equal(cli('publisher',...imported('one')).receipt_id,one.receipt_id)
 assert.equal(issues().length,1);assert.equal(issues()[0].count,1)
 const two=cli('publisher',...imported('two'))
 assert.notEqual(two.event_id,e)
 await until(()=>trace(two.event_id).status==='complete')
 assert.equal(issues().length,1);assert.equal(issues()[0].count,2)
 const corrupt=join(tmp,'bad')
 cpSync(join(root,'one'),corrupt,{recursive:true})
 writeFileSync(join(corrupt,'crash.dmp'),'MDMP')
 const bad=imported('one');bad[3]=corrupt
 assert.match(run('publisher',...bad).stderr,/hash or size mismatch/)
 for(let i=0;i<2;i++){
  cli('operator','events','reprocess','tide',e)
  await sleep(600)
  assert.equal(issues()[0].count,2)
 }
 await stop(server);await start()
 assert.equal(cli('publisher',...imported('two')).receipt_id,two.receipt_id)
 assert.equal(issues()[0].count,2)
 // No CLI, browser or local DB input to the agent.
 agent=spawn(exe,args('agent','mcp'),{windowsHide:true,stdio:['pipe','pipe','inherit']})
 const lines=createInterface({input:agent.stdout})[Symbol.asyncIterator]()
 let id=0
 async function rpc(method,params={}){
   agent.stdin.write(JSON.stringify({jsonrpc:'2.0',id:++id,method,params})+'\n')
   const response=JSON.parse((await lines.next()).value)
   assert(!response.error)
   return response.result
 }
 await rpc('initialize')
 async function call(name,input={}){
   const result=await rpc('tools/call',{name,arguments:{project_id:'tide',...input}})
   assert.equal(result.isError,false,JSON.stringify(result.structuredContent.error))
   return result.structuredContent
 }
 const list=await call('list_issues')
 const issue_id=list.items[0].issue_id
 const detail=await call('get_issue',{issue_id})
 const ctx=await call('get_context',{issue_id})
 const stack=await call('get_stacktrace',{event_id:ctx.event_id})
 const build=await call('get_build',{build_id:stack.build_id})
 const frame=stack.frames.find(f=>f.project)
 const evidence=ctx.facts.find(f=>f.source==='build').value
 assert.equal(detail.count,2);assert.equal(frame.line,100)
 assert.equal(evidence.ci.attempt_id,build.ci.attempt_id)
 assert.equal(build.sources.find(s=>s.kind==='git').commit,pin)
 assert.equal(build.channel,undefined);assert.equal(build.has_lode,suite)
 if(suite){
   const source=build.sources.find(s=>s.kind==='lode')
   const fixed=JSON.parse(readFileSync(join(root,'pin.json')))
   assert.equal(source.revision,fixed.revision)
   assert(fixed.head>source.revision)
   assert.equal(source.depot,'game')
   assert.equal(source.branch,'main')
   assert.equal(evidence.sources.find(s=>s.kind==='lode').revision,fixed.revision)
   assert(!ctx.missing.includes('no_lode_revision'))
   writeFileSync(join(root,'evidence.json'),JSON.stringify({revision:source.revision,file:frame.file,line:frame.line,sha256:build.package.sha256}))
 }
 assert(ctx.missing.includes('no_channel'))
 assert.equal(ctx.missing.includes('stack_incomplete'),stack.stack_complete===false)
 assert.equal(build.run_url,'https://ci.example.org/api/v1/runs/'+build.ci.run_id+'/game')
 assert.doesNotMatch(JSON.stringify({ctx,stack,build}),/shn_|[a-z]:\\\\|MDMP|Bearer /i)
 console.log('MCP',JSON.stringify({issue_id,event_id:ctx.event_id,frame,ci:build.ci,package:build.package,missing:ctx.missing}))
 assert.deepEqual(stack,trace(ctx.event_id))
 assert.deepEqual(build,cli('reader','builds','show','tide',stack.build_id))
 assert.deepEqual(event(ctx.event_id).build,build)
 assert.notEqual(event(e).build.ci.attempt_id,event(two.event_id).build.ci.attempt_id)
 const executablePath=[process.env.SHNIR_CHROME,'C:/Program Files/Google/Chrome/Application/chrome.exe','C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe'].find(p=>p&&existsSync(p))
 browser=await chromium.launch({executablePath})
 const page=await browser.newPage({ignoreHTTPSErrors:true})
 page.setDefaultTimeout(8000)
 await page.goto(url)
 await page.getByLabel('Access token').fill(readFileSync(key('reader'),'utf8'))
 await page.getByRole('button',{name:'Sign in'}).click()
 await page.locator('[data-issue]').first().click()
 await page.getByText('Build provenance').waitFor()
 for(const width of [1200,360]){
   await page.setViewportSize({width,height:840})
   const body=await page.locator('body').innerText()
   for(const text of [frame.file+':'+frame.line,build.package.sha256,pin,build.ci.attempt_id,build.ci.run_id])assert(body.includes(text),text)
   assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
 }
 await browser.close()
 const slow=cli('publisher',...imported('slow'))
 assert.equal(event(slow.event_id).kind,'diagnostic')
 assert(!event(slow.event_id).exception)
 assert.equal(issues().filter(i=>i.kind==='crash')[0].count,2)
 // Channel movement cannot rewrite a recorded attempt or turn a timeout into a crash.
 cli('publisher','builds','assign','tide',b,'qa')
 cli('publisher','builds','assign','tide',two.build_id,'qa')
 const historical=cli('reader','builds','show','tide',b)
 assert.equal(historical.assignments[0].channel,'qa')
 assert.deepEqual(historical.sources,original.sources)
 assert.deepEqual(historical.ci,original.ci)
 assert.equal(historical.package.sha256,original.package.sha256)
 assert.deepEqual(trace(e).frames.find(f=>f.project),after.frames.find(f=>f.project))
 assert.equal(historical.ci.attempt_id,event(e).build.ci.attempt_id)
 assert.equal(historical.channel,undefined)
 assert.equal(historical.package.sha256,build.package.sha256)
 const archive=join(tmp,'snapshot')
 const saved=cli(null,'backup',archive)
 assert(saved.files>=5)
 assert.equal(cli(null,'verify-backup',archive).manifest_sha256,saved.manifest_sha256)
 const recovered=join(tmp,'recovered')
 const recovery=spawnSync(exe,['--json','--data-dir',recovered,'restore',archive,'--approve',saved.manifest_sha256],opts)
 assert.equal(recovery.status,0,recovery.stderr+recovery.stdout)
 assert.deepEqual(JSON.parse(recovery.stdout).counts,saved.counts)
 console.log('A4 passed: two real crashes, one group, separate timeout, stable receipts, MCP / CLI / browser')
}finally{
 await browser?.close()
 await stop(agent);await stop(server)
 rmSync(tmp,{recursive:true,maxRetries:5})
}
