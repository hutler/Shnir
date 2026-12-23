// Explicit, opt-in. Three independent trees with 10 GiB of referenced objects each.
import {mkdtempSync,statfsSync,readFileSync,writeFileSync,rmSync,readdirSync} from 'node:fs'
import {join,resolve,dirname} from 'node:path'
import {execFileSync} from 'node:child_process'
import {createHash,randomBytes} from 'node:crypto'
import {DatabaseSync} from 'node:sqlite'
import assert from 'node:assert/strict'
assert.equal(process.argv[2],'--10gib')
const base=resolve('target'),bin=process.env.SHNIR_EXE||join(base,'release','shnir'+(process.platform==='win32'?'.exe':''))
const disk=statfsSync(base),gib=1024**3
assert.ok(disk.bsize*disk.bavail>35*gib+disk.blocks*disk.bsize*.05)
const work=mkdtempSync(join(base,'scale-')),source=join(work,'source'),backup=join(work,'backup'),target=join(work,'restored')
const cli=(data,...cmd)=>JSON.parse(execFileSync(bin,['--json','--data-dir',data,...cmd],{timeout:1800000,windowsHide:true,encoding:'utf8'}))
const sha=b=>createHash('sha256').update(b).digest('hex')
let db
try{
 cli(source,'init')
 db=new DatabaseSync(join(source,'shnir.db'))
 db.exec("BEGIN;INSERT INTO projects(id,name) VALUES('tide','QA');INSERT INTO notifications(id,project,status,destination) VALUES('old','tide','pending','disabled')")
 const insert=db.prepare("INSERT INTO events VALUES('tide',?,?,'test',unixepoch(),datetime('now'),'{}','complete',NULL,'client')")
 const link=db.prepare("INSERT INTO files VALUES('tide',?,'object','minidump',?,?,'available',?)")
 const payload=randomBytes(64*1024*1024)
 for(let i=0;i<160;i++){
   const id=i.toString(16).padStart(32,'0')
   payload.writeUInt32LE(i)
   writeFileSync(join(source,'blobs',id),payload)
   insert.run(id,id);link.run(id,sha(payload),payload.length,id)
 }
 db.exec("INSERT INTO jobs(project,id,lease,until,tries) SELECT project,id,'interrupted',unixepoch()+500,2 FROM events LIMIT 1;COMMIT")
 db.close();db=undefined
 const snapshot=cli(source,'backup',backup)
 assert.equal(snapshot.files,161)
 assert.equal(cli(source,'verify-backup',backup).manifest_sha256,snapshot.manifest_sha256)
 const t=performance.now()
 const result=cli(target,'restore',backup,'--approve',snapshot.manifest_sha256)
 const elapsed=(performance.now()-t)/1000
 assert.ok(result.new_credentials&&!result.external_delivery&&elapsed<=1800)
 db=new DatabaseSync(join(target,'shnir.db'))
 assert.equal(db.prepare("SELECT count(*) n FROM notifications WHERE status='local' AND destination IS NULL").get().n,1)
 assert.equal(db.prepare("SELECT count(*) n FROM jobs WHERE lease IS NULL AND until=0 AND tries=0").get().n,1)
 assert.equal(db.prepare("PRAGMA foreign_key_check").get(),undefined)
 const rows=db.prepare("SELECT path,sha FROM files JOIN events USING(project,id)").all()
 assert.equal(rows.length,160)
 for(const row of rows)assert.equal(sha(readFileSync(join(target,'blobs',row.path))),row.sha)
 assert.equal(readdirSync(join(target,'blobs')).length,160)
 console.log(JSON.stringify({bytes:160*payload.length,elapsed,hashes:160,queue:1,external:false}))
}finally{
 db?.close()
 assert.equal(dirname(work),base)
 rmSync(work,{recursive:true,maxRetries:4})
}
