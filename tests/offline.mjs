// For use only from an independently verified, unpacked test release.
import {spawnSync} from 'node:child_process'
import {fileURLToPath} from 'node:url'
import {basename,dirname,join,resolve} from 'node:path'
import {cpSync,copyFileSync,mkdtempSync,mkdirSync,rmSync} from 'node:fs'
import assert from 'node:assert/strict'
const qa=dirname(fileURLToPath(import.meta.url)),payload=dirname(qa),pkg=dirname(payload)
const [command,pub,legacy]=process.argv.slice(2)
assert.ok(['audit','smoke','burst','hour','soak','restore-10gib','codex'].includes(command))
const bin=join(payload,process.platform==='win32'?'shnir.exe':'shnir')
const audit=command==='audit'
const report={schema:1,command,status:'error',stages:[],cleanup:false}
let cwd,stage='prepare'
function run(name,...args){
  stage=name
  const started=Date.now()
  const p=spawnSync(process.execPath,[join(qa,name+'.mjs'),...args],{
    cwd,windowsHide:true,stdio:audit?'pipe':'inherit',encoding:'utf8',
    env:{...process.env,SHNIR_EXE:bin}})
  const result={name,ms:Date.now()-started,exit:p.status,ok:false}
  report.stages.push(result)
  if(p.error)throw p.error
  assert.equal(p.status,0,name)
  if(audit&&(name==='ax'||name==='agent-ops'))result.details=JSON.parse(p.stdout)
  result.ok=true
}
try{
  if(audit)assert.ok(pub&&legacy,'expected audit <trusted public key> <previous binary>')
  cwd=mkdtempSync(resolve('shnir-test-'))
  cpSync(join(payload,'examples'),join(cwd,'examples'),{recursive:true})
  copyFileSync(join(payload,'LICENSE'),join(cwd,'LICENSE'))
  mkdirSync(join(cwd,'target'))
  if(audit){
    run('ax',pkg,resolve(pub),bin)
    run('agent-ops',bin,resolve(legacy))
    run('setup',resolve(legacy))
    for(const name of ['backup','maintenance','failures'])run(name)
  }else if(command==='codex')run('codex',bin)
  else if(command==='restore-10gib')run('restore-scale','--10gib')
  else {
    run('a10',command)
    copyFileSync(join(cwd,'target','a10-'+command+'.json'),resolve('a10-'+command+'-'+Date.now()+'.json'))
  }
  report.status='passed'
}catch(error){
  if(!audit)throw error
  report.failedStage=stage
}finally{
  try{
    if(cwd)rmSync(cwd,{recursive:true,force:true,maxRetries:5})
    report.cleanup=true
  }catch(error){
    if(!audit)throw error
    report.failedStage??='cleanup'
    report.status='error'
    report.remaining=basename(cwd)
  }
  if(audit){
    console.log(JSON.stringify(report))
    if(report.status!=='passed')process.exitCode=1
  }
}
