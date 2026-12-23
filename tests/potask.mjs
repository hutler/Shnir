import {tmp,keyfile,cli,P,api,stop,until,start,srv,tokens,init} from './live.mjs'
import {join,resolve} from 'node:path'
import {readFileSync,writeFileSync,rmSync} from 'node:fs'
import {randomUUID} from 'node:crypto'
import assert from 'node:assert/strict'
import {pathToFileURL} from 'node:url'
// Optional real-server check. Both services run in disposable local directories.
// The GPU record is a protocol fixture and has no release or hardware authority.
try{
 assert(process.argv[2]&&process.argv[3],'Usage: node tests/potask.mjs POTASK_BINARY POTASK_SOURCE_ROOT')
 const harness=name=>import(pathToFileURL(resolve(process.argv[3],'tests',name+'.mjs')).href)
 const tracker=await harness('e2e')
 const {withProject,get,post,patch}=tracker
 const {seedSources}=await harness('sources')
 init()
 await start()
 cli('admin','projects','create','tide','Tide')
 for(const role of ['operator','publisher','ingest']){
   cli('admin','token','issue','tide',role,role,'--out',keyfile(role))
   tokens[role]=readFileSync(keyfile(role),'utf8').trim()
 }
 const event=JSON.parse(readFileSync('examples/event.json'))
 await api('ingest',P+'/events','POST',event,202)
 const issue=(await until(async()=>(await api('operator',P+'/issues')).items[0])).issue_id
 await withProject(async({owner,p,base})=>{
  const invite=await post(base+'/members',owner,{username:'QA tester',role:'qa'})
  const qa=(await post('/auth/activate',null,{username:'QA tester',code:invite.code,password:randomUUID()})).token
  const fixture=await seedSources(tracker.root,p.id,'TIDE-1',4)
  const {events,packages,write}=fixture
  write('shnir','crash','tide',events.map(ev=>ev.issue_id==='lighthouse'?{...ev,issue_id:issue}:ev))
  const b=packages[1]
  const {name,sha256,size}=b.package
  await api('publisher',P+'/builds','POST',{schema_version:1,build_id:b.id,release:'candidate',platform:b.platform,
    ci:{provider:'smelter',instance:'ci',project:'tide',run_id:b.run_id,attempt_id:b.attempt_id},package:{name,sha256,size},
    sources:[{kind:'git',root:'code',commit:b.sources[0].oid},{kind:'lode',root:'assets',instance:'source',depot:'game',branch:'main',revision:4}]})
  await post(base+'/connections/sync',owner,{})
  const list=async key=>(await get(base+'/'+key,owner)).items
  const group=await until(async()=>(await list('incidents')).find(g=>g.issue_id===issue))
  const task=(await post(base+'/incidents/'+group.id+'/resolve',owner,{title:'Check grouped crash'},{revision:group.revision})).task_id
  const card=base+'/tasks/'+task
  const rev=async()=>({revision:(await get(card,owner)).revision})
  await patch(card,owner,{qa_profile:'animation'},(await rev()).revision)
  const changes=await list('changes')
  for(const src of b.sources){
   const c=changes.find(c=>c.source.instance===src.instance&&(src.oid?c.source.oid===src.oid:c.source.revision===src.revision))
   await post(card+'/evidence',owner,{change_id:c.id,role:'fix'},await rev())
  }
  const candidate=(await get(card+'/evidence',owner)).packages.find(pkg=>pkg.external_id===b.id)
  assert.equal(candidate.quality,'confirmed')
  const cycle=await post(card+'/qa/select',owner,{candidate_id:candidate.id},await rev())
  const path=join(tmp,'export.json')
  const command=['potask','tide',issue,b.id,path,'--instance','crash']
  const importQa=async()=>{
    const snapshot=await get(card+'/qa',owner)
    console.log('Live tracker projection',snapshot.profile,snapshot.revision,snapshot.verdicts.length,snapshot.checks?.length)
    writeFileSync(path,JSON.stringify({data:snapshot}))
    const preview=cli('operator',...command)
    return cli('operator',...command,'--approve',preview.plan_id)
  }
  const partial=await importQa()
  assert.equal(partial.status,'Investigating')
  const record={cycle_id:cycle.cycle_id,candidate_id:candidate.id,result:'passed',scenario:'Isolated API integration simulation only'}
  await post(card+'/qa/verdict',qa,{...record,check_kind:'automation'},await rev())
  const waiting=await importQa()
  assert.equal(waiting.status,'Investigating')
  await post(card+'/qa/verdict',qa,{...record,check_kind:'gpu',device:'Simulator fixture',graphics_api:'D3D12'},await rev())
  const passed=await importQa()
  assert.equal(passed.status,'Resolved')
  assert.equal(passed.qa.sha256,sha256)
  assert.equal(passed.qa.task_key,'TIDE-1')
  assert.equal(cli('operator',...command).repeated,true)
  console.log('Live POTaskUHA -> Shnir verified, task mapped, cycle selected, approved and replayed')
 })
}finally{
 await stop(srv)
 rmSync(tmp,{recursive:true,maxRetries:5})
}
