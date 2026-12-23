// Linux supports build and package evidence. Never fabricate a native Windows stack.
import {readFileSync,writeFileSync,rmSync} from 'node:fs'
import {resolve,join} from 'node:path'
import assert from 'node:assert/strict'
import {init,start,stop,srv,cli,keyfile,tmp,until,url} from './live.mjs'
const root=resolve(process.env.SHNIR_SUITE_ROUND==='2'?'target/suite-again':'target/suite')
const profile=join(tmp,'profile.json')
const mapping=JSON.parse(readFileSync('examples/suite.json'))
delete mapping.lode
mapping.shnir.origin=url
writeFileSync(profile,JSON.stringify(mapping))
const pin=JSON.parse(readFileSync(join(root,'pin.json')))
const ingest=dir=>cli('publisher','import','smelter','tide',join(root,dir),'--profile',profile,'--source-commit',process.env.SHNIR_TEST_SMELTER_PIN)
try{
 init();await start()
 cli('admin','projects','create','tide','QA')
 for(const role of ['publisher','agent'])cli('admin','token','issue','tide',role,role,'--out',keyfile(role),...role==='agent'?['--owner','qa']:[])
 for(const name of ['one','two','slow']){
   const result=ingest(name)
   const {build_id,event_id,receipt_id}=result
   assert.equal(ingest(name).receipt_id,receipt_id)
   await until(()=>!cli('admin','stats','tide').jobs)
   const event=cli('agent','events','show','tide',event_id)
   const build=cli('agent','builds','show','tide',build_id)
   const report=JSON.parse(readFileSync(join(root,name,'report.json')))
   assert.equal(event.kind,name==='slow'?'diagnostic':'crash')
   assert.equal(build.ci.attempt_id,report.attempt_id)
   assert.equal(build.package.sha256,report.build.sha256)
   const source=build.sources.find(s=>s.kind==='lode')
   assert.equal(source.revision,pin.revision)
   assert.ok(source.revision<pin.head)
   if(name==='one'){
     const input=join(tmp,'context.json')
     writeFileSync(input,JSON.stringify({project_id:'tide',event_id,issue_id:event.issue_id}))
     const ctx=cli('agent','op','get_context','--input',input)
     const fact=ctx.facts.find(f=>f.source==='build').value
     assert.equal(fact.sources.find(s=>s.kind==='lode').revision,pin.revision)
     assert.equal(fact.ci.attempt_id,report.attempt_id)
     assert.ok(!ctx.missing.includes('no_lode_revision'))
     assert.ok(!event.trace.frames?.some(f=>f.line))
     writeFileSync(join(root,'evidence.json'),JSON.stringify({revision:source.revision,file:null,sha256:build.package.sha256}))
   }
 }
 assert.equal(cli('admin','stats','tide').accepted,3)
 console.log('Linux suite: real crash pair and timeout, pinned Lode revision, Smelter attempt and package hash, no invented source line')
}finally{await stop(srv);rmSync(tmp,{recursive:true,maxRetries:5})}
