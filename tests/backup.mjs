import assert from 'node:assert/strict'
import {createHash} from 'node:crypto'
import {DatabaseSync} from 'node:sqlite'
import {spawn,spawnSync} from 'node:child_process'
import {existsSync,readFileSync,readdirSync,rmSync,writeFileSync} from 'node:fs'
import {join} from 'node:path'
import {exe,tmp,data,url,keyfile,cli,P,api,stop,until,start,srv,tokens,init,ca} from './live.mjs'

const archive=join(tmp,'snapshot 1'), restored=join(tmp,'restored')
const sha=data=>createHash('sha256').update(data).digest('hex')
const run=(root,...cmd)=>spawnSync(exe,['--json','--data-dir',root,'--server',url,...cmd],{windowsHide:true,encoding:'utf8',timeout:15000})
function ok(root,...cmd){
  const result=run(root,...cmd)
  assert.equal(result.status,0,result.stderr)
  assert.doesNotMatch(result.stdout,/shn_/)
  return JSON.parse(result.stdout)
}
function refused(root,...cmd){
  const result=run(root,...cmd)
  assert(result.status>0 && JSON.parse(result.stdout).error.code)
  return JSON.parse(result.stdout).error.code
}
let copy
try{
  init()
  await start()
  cli('admin','projects','create','tide','Tide')
  cli('admin','token','issue','tide','sender','ingest','--out',keyfile('sender'))
  tokens.sender=readFileSync(keyfile('sender'),'utf8')
  const log=Buffer.from('test attachment')
  const event={...JSON.parse(readFileSync('examples/event.json')),occurred_at:new Date().toISOString(),
    event_id:'file',attachments:[{kind:'log',file_id:'log',size:log.length,sha256:sha(log)}]}
  const receipt=await api('sender',P+'/events','POST',event,202)
  await api('sender',P+'/events/file/attachments/log','PUT',log,201)
  await until(async()=> (await api('admin',P+'/events/file')).state==='complete' && (await api('admin',P+'/stats')).jobs===0)
  const issue=(await api('admin',P+'/issues')).items[0]
  // Hold a real reprocessing job under a simulated interrupted worker lease.
  const db=new DatabaseSync(join(data,'shnir.db'))
  const symbol='a'.repeat(32),bytes=Buffer.from('fixture')
  writeFileSync(join(data,'symbols',symbol),bytes)
  db.exec('PRAGMA busy_timeout=5000')
  db.prepare("INSERT INTO symbols VALUES('tide','fixture','pdb',?,?,?)").run(sha(bytes),bytes.length,symbol)
  db.exec("INSERT INTO jobs(project,id,lease,until,tries) VALUES('tide','file','old-worker',unixepoch()+3600,2)")
  db.exec("INSERT INTO notifications(id,project,status,destination) VALUES('old','tide','pending','disabled')")
  const snapshot=ok(data,'backup',archive)
  assert.deepEqual(snapshot.counts,{issues:1,events:1,jobs:1})
  assert.equal(snapshot.files,3)
  assert.equal(db.prepare('SELECT lease FROM jobs').get().lease,'old-worker')
  db.close()
  assert.equal((await api('sender',P+'/events','POST',event)).receipt_id,receipt.receipt_id)
  assert.deepEqual(readdirSync(archive).sort(),['blobs','manifest.json','shnir.db','symbols'])
  const checked=ok(data,'verify-backup',archive)
  assert.deepEqual(checked,{...snapshot,operation:'verify'})
  const restore=['restore',archive,'--approve',snapshot.manifest_sha256]
  assert.equal(refused(data,...restore),'destination_exists')
  refused(data,'backup',archive)
  assert.equal(refused(restored,'restore',archive,'--approve','incorrect'),'approval_mismatch')
  assert(!existsSync(restored))
  const output=ok(restored,...restore)
  assert(output.new_credentials && !output.external_delivery)
  assert(!readFileSync(join(restored,'cert.pem')).equals(ca))
  assert.deepEqual(readFileSync(join(restored,'symbols',symbol)),bytes)
  const fresh=new DatabaseSync(join(restored,'shnir.db'),{readOnly:true})
  assert.equal(fresh.prepare('SELECT count(*) n FROM keys').get().n,1)
  assert.equal(fresh.prepare('SELECT status FROM notifications').get().status,'local')
  assert.equal(fresh.prepare('SELECT lease FROM jobs').get().lease,null)
  fresh.close()
  const object=join(archive,'blobs',readdirSync(join(archive,'blobs'))[0])
  writeFileSync(object,'broken')
  assert.equal(refused(data,'verify-backup',archive),'invalid_backup')
  assert.equal(refused(join(tmp,'invalid'),...restore),'invalid_backup')
  assert(!existsSync(join(tmp,'invalid')))
  writeFileSync(object,log)
  writeFileSync(join(archive,'manifest.json'),'{}')
  refused(data,'verify-backup',archive)
  refused(restored,...restore)
  assert.equal((await api('admin',P+'/issues')).items[0].issue_id,issue.issue_id)
  await stop(srv)
  copy=spawn(exe,['--data-dir',restored,'serve','--listen',new URL(url).host],{windowsHide:true,stdio:'ignore'})
  const admin=['--token-file',join(restored,'admin.token')]
  await until(()=>run(restored,...admin,'whoami').status===0)
  refused(restored,'--token-file',keyfile('admin'),'whoami')
  await until(()=>ok(restored,...admin,'stats','tide').jobs===0)
  const items=ok(restored,...admin,'issues','list','tide').items
  assert.equal(items.length,1)
  assert.equal(items[0].issue_id,issue.issue_id)
  assert.equal(items[0].count,1)
  assert(!readdirSync(tmp).some(name=>name.startsWith('.shnir-stage-')))
  console.log('Backup passed: live SQLite, blob, symbol, interrupted lease, credential reset, corruption and non-overwrite')
}finally{
  await stop(copy)
  await stop(srv)
  rmSync(tmp,{recursive:true,maxRetries:5})
}
