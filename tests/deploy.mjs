import assert from 'node:assert/strict'
import {spawnSync} from 'node:child_process'
import {createServer} from 'node:net'
import {once} from 'node:events'
import {setTimeout as delay} from 'node:timers/promises'
import {resolve,join} from 'node:path'
import {mkdtempSync,writeFileSync,readFileSync,rmSync,existsSync,mkdirSync} from 'node:fs'
const root=mkdtempSync(resolve('target/deploy test-'))
const exe=resolve('target',process.env.SHNIR_MODE||'debug','shnir'+(process.platform==='win32'?'.exe':''))
const data=join(root,'state'),config=join(root,'deploy.json')
const socket=createServer().listen(0,'127.0.0.1')
await once(socket,'listening')
const host='127.0.0.1:'+socket.address().port
const cfg={schema_version:1,listen:host,project:'tide',owner:'qa'}
const save=c=>writeFileSync(config,JSON.stringify(c))
const call=(dir,...args)=>{
 const r=spawnSync(exe,['--data-dir',dir,...args,'--json'],{encoding:'utf8',timeout:30000,windowsHide:true})
 if(r.error)console.error(r.error.code,r.stdout)
 assert(!r.error && r.stdout.trim(),r.stderr)
 assert(!/shn_[a-f0-9]{32}/.test(r.stdout))
 const v=JSON.parse(r.stdout)
 assert.equal(r.status===0,!v.error,JSON.stringify(v))
 return v
}
const run=(mode,...args)=>call(data,'deploy',mode,'--config',config,...args)
let pid
async function stop(){
 if(pid){process.kill(pid);pid=undefined;await delay(400)}
}
try{
 save(cfg)
 assert.equal(run('plan').error.code,'listen_unavailable')
 await new Promise(r=>socket.close(r))
 const plan=run('plan')
 assert(plan.ok && !existsSync(data))
 assert.equal(run('apply').error.code,'approval_required')
 save({...cfg,project:'other'})
 assert.equal(run('apply','--approve',plan.plan_id).error.code,'approval_required')
 assert(!existsSync(data))
 save(cfg)
 assert.equal(call(join(root,'missing','state'),'deploy','plan','--config',config).error.code,'deployment_io')
 const first=run('apply','--approve',plan.plan_id)
 pid=first.pid
 assert(first.ok && first.changed && first.check.ready,JSON.stringify(first))
 const files=['cert.pem','key.pem','agent.token','ingest.token','admin.token']
 const original=files.map(f=>readFileSync(join(data,f)))
 const verify=()=>{
   files.forEach((f,i)=>assert(original[i].equals(readFileSync(join(data,f)))))
   const check=run('check')
   assert(check.ok && check.check.identity.role==='agent'&&check.check.server_version===plan.version)
   assert.equal(run('apply','--approve',plan.plan_id).changed,false)
 }
 verify()
 const auth=['--server','https://'+host,'--token-file',join(data,'ingest.token')]
 assert.equal(call(data,...auth,'probe','tide').stored,false)
 const admin=['--server','https://'+host,'--token-file',join(data,'admin.token')]
 assert.equal(call(data,...admin,'issues','list','tide').items.length,0)
 assert.equal(call(data,...admin,'projects','create','retain','Retain').project_id,'retain')
 await stop()
 assert.equal(run('check').error.code,'not_running')
 const recovery=run('plan')
 assert.deepEqual(recovery.actions,['start','check'])
 const again=run('apply','--approve',recovery.plan_id)
 pid=again.pid
 assert(again.ok && again.changed)
 verify()
 assert(call(data,...admin,'projects','list').items.some(p=>p.project_id==='retain'))
 await stop()
 writeFileSync(join(data,'cert.pem'),'not-a-cert')
 assert.equal(run('plan').error.code,'invalid_tls_pair')
 assert.equal(readFileSync(join(data,'cert.pem'),'utf8'),'not-a-cert')
 const incomplete=join(root,'partial')
 mkdirSync(incomplete)
 assert.equal(call(incomplete,'deploy','plan','--config',config).error.code,'incomplete_installation')
 console.log('Deploy passed',plan.version,process.platform,'approval, port, TLS, authenticated probe, restart, no rotation')
}finally{
 socket.close()
 await stop()
 rmSync(root,{recursive:true,maxRetries:8})
}
