// Run from the Shnir root with a built, exported Smelter v1.0.6 in target/pilot.
import {setup,until} from '../target/pilot/tests/harness.mjs'
import {execFileSync} from 'node:child_process'
import {join,resolve} from 'node:path'
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs'
import {createHash} from 'node:crypto'
import assert from 'node:assert/strict'
const sha=p=>createHash('sha256').update(readFileSync(p)).digest('hex')
const json=(p,v)=>writeFileSync(p,JSON.stringify(v,null,2))
const root=resolve('target/tide'),src=resolve('target/pilot/examples/scene')
const tool=process.env.CMAKE || 'cmake'
assert.equal(readFileSync(join(src,'main.cpp'),'utf8').split('\n').findIndex(line=>line.includes('RaiseException('))+1,100)
assert.match(readFileSync('target/pilot/Cargo.toml','utf8'),/version = "1\.0\.6"/)
function build(dir){
  mkdirSync(dir,{recursive:true})
  const run=(...args)=>execFileSync(tool,args,{windowsHide:true,stdio:'inherit'})
  run('-S',src,'-B',join(dir,'out'),'-A','x64','-DCMAKE_CXX_FLAGS_RELWITHDEBINFO=/Zi /Od /DNDEBUG','-DCMAKE_EXE_LINKER_FLAGS_RELWITHDEBINFO=/DEBUG:FULL /INCREMENTAL:NO')
  run('--build',join(dir,'out'),'--config','RelWithDebInfo')
}
build(root)
build(join(root,'other'))
const exe=join(root,'scene.exe')
const h=await setup()
const {cli,serverDir,dir,bin}=h
const config=join(serverDir,'tide.yml'),manifest=join(dir,'test.json')
try{
  json(join(serverDir,'projects.json'),{projects:[{name:'tide',file:'tide.yml'}]})
  json(config,{version:1,jobs:{tide:{command:[bin('smelter-game'),manifest],artifacts:['scene.exe','game.jsonl','junit.xml','crash.dmp'],timeout_secs:180}}})
  await h.startServer()
  h.startAgent('tide')
  for(const [name,mode] of [['one','crash'],['two','crash'],['slow','timeout']]){
    const dest=join(root,name)
    mkdirSync(dest,{recursive:true})
    json(manifest,{engine:'Tide 1.0',scene:'Cove',camera:'harbor',seed:42,time_ms:1000,settings:'640x360',warmup:5,
      assets:[{path:join(src,'tide.hlsl'),sha256:sha(join(src,'tide.hlsl'))}],
      build:[[process.execPath,'-e','require("node:fs").copyFileSync(process.argv[1],"scene.exe")',exe]],
      ...JSON.parse(readFileSync(join(root,'out/toolchain.json'))),game:['./scene.exe',mode,'cpu'],package:'scene.exe',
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
    json(join(dest,'plan.json'),cli('details',start.pipeline_id||start.id))
    for(const f of files.filter(f=>['scene.exe','game.jsonl','crash.dmp'].includes(f.path))){
      const p=join(dest,f.path)
      cli('download',id,f.path,'--out',p)
      assert.equal(sha(p),f.sha256)
      assert.equal(f.attempt_id,report.attempt_id)
    }
    console.log(name,id,report.attempt_id,report.build.sha256,report.dump?.sha256)
  }
}finally{await h.cleanup()}
