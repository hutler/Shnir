// Local baseline for AX. Use an isolated directory and never print command output or credentials.
import {spawn,spawnSync} from 'node:child_process'
import {mkdtempSync,readFileSync,rmSync,writeFileSync} from 'node:fs'
import {once} from 'node:events'
import {createServer} from 'node:net'
import {join,resolve} from 'node:path'
import {tmpdir} from 'node:os'
import {setTimeout as delay} from 'node:timers/promises'
import assert from 'node:assert/strict'
const exe=resolve(process.argv[2]||('target/debug/shnir'+(process.platform==='win32'?'.exe':'')))
const env={...process.env}
for(const k of Object.keys(env))if(k.startsWith('SHNIR_'))delete env[k]
const reserve=createServer().listen(0,'127.0.0.1')
await once(reserve,'listening')
const host='127.0.0.1:'+reserve.address().port
await new Promise(resolve=>reserve.close(resolve))
const root=mkdtempSync(join(tmpdir(),'shnir-ax-')),data=join(root,'state')
const opts={windowsHide:true,cwd:root,env,encoding:'utf8',timeout:15000}
const args=['--data-dir',data,'--server','https://'+host,'--json']
let server
const key=name=>join(data,name+'.token')
const checks=[]
const profile=join(root,'suite.json')
const suite=JSON.parse(readFileSync(new URL('../examples/suite.json',import.meta.url)))
suite.shnir.project_id='test'
suite.shnir.origin='https://'+host
writeFileSync(profile,JSON.stringify(suite))
function call(actor,...cmd){
 const result=spawnSync(exe,[...args,...actor?['--token-file',key(actor)]:[],...cmd],opts)
 assert(!result.error,'CLI not responding')
 assert(!/shn_[a-f0-9]{32,}/i.test(result.stdout+result.stderr),'credential exposure')
 let value
 try{value=JSON.parse(result.stdout)}catch{}
 return {code:result.status,value}
}
function check(label,actor,cmd,status=0){
 const {code,value}=call(actor,...cmd)
 checks.push({label,code,structured:!!value,error:value?.error?.code})
 if(status!==null){assert.equal(code,status,label);assert(value,label)}
 return value
}
try{
 const version=spawnSync(exe,['--version'],opts).stdout.trim()
 const current=call(null,'doctor','--help').code===0
 if(current){
  assert.equal(check('new_host',null,['doctor'],1).error.code,'not_initialized')
  assert.equal(check('unknown_command',null,['missing-command'],2).error.code,'invalid_arguments')
 }
 check('init',null,['init'])
 const ca=readFileSync(join(data,'cert.pem')),token=readFileSync(key('admin'))
 const again=check('init_again',null,['init'],null)
 if(current)assert.equal(again.error.code,'data_dir_exists')
 assert(ca.equals(readFileSync(join(data,'cert.pem')))&&token.equals(readFileSync(key('admin'))))
 if(current){
   assert(check('offline',null,['doctor','--profile',profile,'--listen',host]).ok)
   const bad=join(root,'bad.json')
   for(const v of [{...suite,token:'example'},{...suite,schema_version:2},{...suite,lode:{...suite.lode,origin:'https://me:password@example.org'}}]){
     writeFileSync(bad,JSON.stringify(v))
     assert.equal(check('bad_profile',null,['doctor','--profile',bad],1).error.code,'invalid_profile')
   }
 }
 for(const command of current?['backup','restore']:['doctor','backup','restore'])check(command,null,[command,'--help'],null)
 server=spawn(exe,[...args,'serve','--listen',host],{cwd:root,env,windowsHide:true,stdio:'ignore'})
 for(let i=0;i<80;i++){if(call('admin','whoami').code===0)break;await delay(100)}
 check('identity','admin',['whoami'])
 check('create','admin',['projects','create','test','Test'])
 check('create_again','admin',['projects','create','test','Test'],null)
 check('delegate','admin',['token','issue','test','bot','agent','--owner','qa','--out',key('bot')])
 const identity=check('agent_identity','bot',['whoami'])
 assert.equal(identity.role,'agent')
 if(process.argv[3]){
   const legacy=resolve(process.argv[3])
   for(const cmd of ['whoami','capabilities']){
     const r=spawnSync(legacy,[...args,'--token-file',key('bot'),cmd],opts)
     assert.equal(r.status,0,cmd)
     const body=JSON.parse(r.stdout)
     assert(cmd==='whoami'?body.actor_id==='bot':body.operations.includes('get_context'))
     checks.push({label:'legacy_'+cmd,code:r.status,structured:true})
   }
 }
 const cap=check('capabilities','bot',['capabilities'])
 assert(cap.operations.includes('get_stacktrace'))
 if(current){
   const cmd=['doctor','--online','--profile',profile]
   const probe=check('online','bot',cmd)
   assert(probe.ok && probe.changed===false)
   assert.equal(probe.identity.actor_id,'bot')
   assert.equal(probe.server_version,cap.server_version)
   assert.equal(check('port_in_use',null,['doctor','--listen',host],1).error.code,'listen_unavailable')
   writeFileSync(profile,JSON.stringify({...suite,shnir:{...suite.shnir,origin:'https://example.invalid'}}))
   assert.equal(check('blocked_origin','bot',cmd,1).error.code,'origin_mismatch')
 }
 check('no_self_escalation','bot',['projects','create','other','Other'],3)
 check('admin_preview','admin',['cleanup'])
 check('revoke','admin',['token','revoke','test','bot'])
 check('revoked','bot',['whoami'],3)
 console.log(JSON.stringify({version,platform:process.platform,checks,operations:cap.operations.length,serverVersion:cap.server_version??null},null,2))
}finally{
 if(server&&server.exitCode===null){const done=once(server,'exit');server.kill();await done}
 rmSync(root,{recursive:true,maxRetries:5})
}
