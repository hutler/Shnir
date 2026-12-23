// Run from the Shnir root with a built, exported Smelter v1.0.6 in target/pilot.
import {setup,until} from '../target/pilot/tests/harness.mjs'
import {execFileSync} from 'node:child_process'
import {join,resolve} from 'node:path'
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs'
import {createHash} from 'node:crypto'
import assert from 'node:assert/strict'
const sha=p=>createHash('sha256').update(readFileSync(p)).digest('hex')
const json=(p,v)=>writeFileSync(p,JSON.stringify(v,null,2))
const win=process.platform==='win32',scene=win?'scene.exe':'scene'
const suite=process.env.SHNIR_TEST_LODE==='1'
const root=resolve(suite?(process.env.SHNIR_SUITE_ROUND==='2'?'target/suite-again':'target/suite'):'target/tide'),src=resolve('target/pilot/examples/scene')
const tool=process.env.CMAKE || 'cmake'
assert.equal(readFileSync(join(src,'main.cpp'),'utf8').split('\n').findIndex(line=>line.includes('RaiseException('))+1,100)
const versions={'07dbdd9e70b7c878449f2b42f512ecac442b3bee':'1.0.6','e90867659282b2d54b9c1ba4bac2f4bd64592d6b':'1.2.0'}
const pin=process.env.SHNIR_TEST_SMELTER_PIN||'07dbdd9e70b7c878449f2b42f512ecac442b3bee'
assert(versions[pin]&&readFileSync('target/pilot/Cargo.toml','utf8').includes('version = "'+versions[pin]+'"'))
function build(dir){
  mkdirSync(dir,{recursive:true})
  const run=(...args)=>execFileSync(tool,args,{windowsHide:true,stdio:'inherit'})
  if(!win){
    run('-S',src,'-B',join(dir,'out'),'-DCMAKE_BUILD_TYPE=Release')
    run('--build',join(dir,'out'),'--config','Release')
    return
  }
  run('-S',src,'-B',join(dir,'out'),'-A','x64','-DCMAKE_CXX_FLAGS_RELWITHDEBINFO=/Zi /Od /DNDEBUG','-DCMAKE_EXE_LINKER_FLAGS_RELWITHDEBINFO=/DEBUG:FULL /INCREMENTAL:NO')
  run('--build',join(dir,'out'),'--config','RelWithDebInfo')
}
build(root)
build(join(root,'other'))
const exe=join(root,scene)
const h=await setup()
let depot,revision
const {cli,serverDir,dir,bin}=h
const config=join(serverDir,'tide.yml'),manifest=join(dir,'test.json')
try{
  if(suite){
    const {setupLode}=await import('../target/pilot/tests/lode.mjs')
    depot=await setupLode(join(root,'depot'),writer=>{
      writeFileSync(join(writer,scene),readFileSync(exe))
      writeFileSync(join(writer,'main.cpp'),readFileSync(join(src,'main.cpp')))
    })
    Object.assign(process.env,depot.env)
    revision=depot.cli(depot.writer,'log','--depot','game','--branch','main','-n','1').revisions[0].rev
  }
  json(join(serverDir,'projects.json'),{projects:[{name:'tide',file:'tide.yml'}]})
  json(config,{version:1,...(depot?{sources:[{kind:'lode',url:depot.url,branch:'main',path:'assets'}]}:{}),jobs:{tide:{command:[bin('smelter-game'),manifest],artifacts:[scene,'game.jsonl','junit.xml','crash.dmp'],timeout_secs:180}}})
  await h.startServer()
  if(suite){
    const profile=JSON.parse(readFileSync('examples/suite.json'))
    profile.smelter.origin=h.serverUrl
    const configPath=join(dir,'suite.json')
    json(configPath,profile)
    const check=JSON.parse(execFileSync(resolve(process.env.SHNIR_EXE||'target/debug/shnir.exe'),[
      '--json','--server',h.serverUrl,'--ca',join(serverDir,'cert.pem'),
      'doctor','--online','--profile',configPath,'--peer','smelter',
      '--peer-token-file',join(serverDir,'reader.token')
    ],{windowsHide:true}))
    assert.equal(check.check,'reader_access')
    assert.equal(check.product,'smelter')
  }
  h.startAgent('tide')
  for(const [name,mode] of [['one','crash'],['two','crash'],['slow','timeout']]){
    const dest=join(root,name)
    mkdirSync(dest,{recursive:true})
    json(manifest,{engine:'Tide 1.0',scene:'Cove',camera:'harbor',seed:42,time_ms:1000,settings:'640x360',warmup:5,
      assets:[{path:join(src,'tide.hlsl'),sha256:sha(join(src,'tide.hlsl'))}],
      build:[[process.execPath,'-e','const fs=require("node:fs");fs.copyFileSync(process.argv[1],process.argv[2]);if(process.platform!=="win32")fs.chmodSync(process.argv[2],0o755)',suite?'assets/'+scene:exe,scene]],
      ...JSON.parse(readFileSync(join(root,'out/toolchain.json'))),game:['./'+scene,mode,'cpu'],package:scene,
      timeout_secs:mode==='timeout'?1:25,gpu:'software',driver:'software',max_diff:0.001,max_bytes:32*1024*1024})
    const start=cli('start','tide')
    const id=start.runs[0].run_id
    const run=await until(()=>{const r=cli('status',id);return ['failed','lost','succeeded'].includes(r.status)&&r},90000)
    assert.equal(run.status,'failed')
    const report=cli('--role','reader','game',id),files=cli('artifacts',id)
    assert.equal(report.result.status,mode)
    assert.equal(report.build.sha256,sha(exe))
    assert(!files.some(f=>f.path.endsWith('.pdb')))
    json(join(dest,'report.json'),report)
    json(join(dest,'artifacts.json'),files)
    const plan=cli('details',start.pipeline_id||start.id)
    if(suite)assert.equal(plan.plan.sources[0].revision,String(revision))
    json(join(dest,'plan.json'),plan)
    for(const f of files.filter(f=>[scene,'game.jsonl','crash.dmp'].includes(f.path))){
      const p=join(dir,name+'-'+f.path)
      cli('download',id,f.path,'--out',p)
      assert.equal(sha(p),f.sha256)
      writeFileSync(join(dest,f.path),readFileSync(p))
      assert.equal(f.attempt_id,report.attempt_id)
    }
    console.log(name,id,report.attempt_id,report.build.sha256,report.dump?.sha256)
  }
  if(suite){
    const head=depot.advance().rev
    assert(head>revision)
    json(join(root,'pin.json'),{revision,head})
    const env=Object.fromEntries(Object.entries(process.env).filter(([k])=>!k.startsWith('LODE_')))
    execFileSync(process.execPath,[win?'tests/pilot.mjs':'tests/portable-pilot.mjs'],{env,stdio:'inherit',windowsHide:true})
    const evidence=JSON.parse(readFileSync(join(root,'evidence.json')))
    assert.equal(evidence.revision,revision)
    if(win)assert.equal(evidence.file,'main.cpp')
    assert.equal(evidence.sha256,sha(exe))
    const checkout=join(dir,'pinned')
    depot.cli(dir,'checkout',depot.url,checkout)
    depot.cli(checkout,'update','--rev',String(evidence.revision))
    assert.equal(sha(join(checkout,scene)),sha(exe))
    assert.equal(sha(join(checkout,'main.cpp')),sha(join(src,'main.cpp')))
    if(win){
      const line=readFileSync(join(checkout,evidence.file),'utf8').split('\n')[evidence.line-1]
      assert(line.includes('RaiseException('))
    }else assert.equal(evidence.file,null)
    console.log('Lode head',head,'pinned package and source verified at',revision)
  }
}finally{await h.cleanup();await depot?.cleanup()}
