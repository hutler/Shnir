import {DatabaseSync} from 'node:sqlite'
import {spawnSync} from 'node:child_process'
import {createHash} from 'node:crypto'
import {readFileSync,rmSync,existsSync} from 'node:fs'
import {join} from 'node:path'
import assert from 'node:assert/strict'
import {chromium} from '../web/node_modules/playwright-core/index.mjs'
import {exe,args,cli,url,data,tmp,init,start,stop,srv,keyfile,tokens,api,P,until} from './live.mjs'
let browser,db
try{
 init();await start()
 cli('admin','projects','create','tide','QA-private')
 cli('admin','projects','create','other','Other')
 for(const [a,role] of [['sender','ingest'],['reader','reader']]){
   cli('admin','token','issue','tide',a,role,'--out',keyfile(a))
   tokens[a]=readFileSync(keyfile(a),'utf8').trim()
 }
 const event=JSON.parse(readFileSync('examples/event.json'))
 const bytes=Buffer.from('private attachment')
 event.attachments=[{kind:'log',file_id:'log',size:bytes.length,sha256:createHash('sha256').update(bytes).digest('hex')}]
 await api('sender',P+'/events','POST',event,202)
 await api('sender',P+'/events/'+event.event_id+'/attachments/log','PUT',bytes,201)
 await until(async()=>!(await api('admin',P+'/stats')).jobs)
 await api('sender',P+'/events','POST',{schema_version:1,bad:true},400)
 await api('reader','/storage','GET',null,403)
 db=new DatabaseSync(join(data,'shnir.db'))
 db.exec("PRAGMA busy_timeout=5000;UPDATE events SET accepted=unixepoch()-16*86400;INSERT INTO counters VALUES('tide','rejected_private-probe',8);INSERT INTO counters VALUES('other','accepted',3)")
 const file=join(data,'blobs',db.prepare('SELECT path FROM files').get().path)
 const report=cli('admin','server-status')
 assert.equal(report.cleanup.files,1)
 assert.equal(report.counters.rejected_invalid_payload,1)
 assert.equal(report.counters.rejected_other,8)
 assert.doesNotMatch(JSON.stringify(report),/QA-private|Inventory|private-probe|shn_|tide|attachment/)
 assert.ok(existsSync(file))
 db.close();db=undefined
 const executablePath=[process.env.SHNIR_CHROME,'C:/Program Files/Google/Chrome/Application/chrome.exe','C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe','/usr/bin/google-chrome','/usr/bin/chromium'].find(p=>p&&existsSync(p))
 browser=await chromium.launch({executablePath})
 const page=await browser.newPage({ignoreHTTPSErrors:true})
 page.setDefaultTimeout(6000)
 await page.goto(url+'/#project=tide')
 await page.getByLabel('Access token').fill(tokens.admin)
 await page.getByRole('button',{name:'Sign in'}).click()
 await page.getByRole('link',{name:'Server'}).click()
 await page.getByText('Cleanup preview').waitFor()
 const download=page.waitForEvent('download')
 await page.getByText('Download diagnostics').click()
 const exported=JSON.parse(readFileSync(await (await download).path()))
 assert.deepEqual(exported.counters,report.counters)
 page.on('dialog',d=>d.accept())
 await page.getByText('Archive project').click()
 await page.getByText('Restore project').waitFor()
 await browser.close();browser=undefined
 await api('sender',P+'/events','POST',event,403)
 const purge=(actor,id,...rest)=>JSON.parse(spawnSync(exe,args(actor,'purge',id,...rest),{encoding:'utf8',windowsHide:true}).stdout)
 assert.equal(purge('admin','tide').error.code,'store_unavailable')
 await stop(srv)
 assert.equal(purge('reader','tide').error.code,'permission_denied')
 assert.equal(purge('admin','other').error.code,'archive_first')
 const plan=purge('admin','tide')
 assert.equal(plan.plan.remove.events,1)
 assert.equal(purge('admin','tide','--approve','incorrect').error.code,'stale_plan')
 assert.equal(purge('admin','tide','--approve',plan.approve).unlinked_failed,0)
 assert.ok(!existsSync(file))
 await start()
 assert.equal((await api('admin','/projects/other/stats')).accepted,3)
 await api('reader',P+'/stats','GET',null,401)
 await api('admin',P+'/stats','GET',null,404)
 console.log('Storage: redacted web export, cleanup preview, archive, offline approval, credentials, blobs and second project OK')
}finally{
 db?.close();await browser?.close();await stop(srv);rmSync(tmp,{recursive:true,force:true})
}
