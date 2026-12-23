import {execFileSync,spawnSync} from 'node:child_process'
import {createHash} from 'node:crypto'
import {readFileSync,rmSync,readdirSync,existsSync} from 'node:fs'
import {join} from 'node:path'
import {request,createServer} from 'node:https'
import {once} from 'node:events'
import {promisify} from 'node:util'
import {execFile} from 'node:child_process'
import assert from 'node:assert/strict'
import {api,cli,data,exe,init,keyfile,P,srv,start,stop,tmp,tokens,until,url,ca,args} from './live.mjs'

let expired
try{
 init();await start('--quota-mib','1','--max-events','1')
 cli('admin','projects','create','tide','QA')
 cli('admin','token','issue','tide','sender','ingest','--out',keyfile('sender'))
 tokens.sender=readFileSync(keyfile('sender'),'utf8').trim()
 const event=JSON.parse(readFileSync('examples/event.json'))
 const payload=Buffer.alloc(1024*1024+1,19)
 event.attachments=[{kind:'log',file_id:'log',size:payload.length,sha256:createHash('sha256').update(payload).digest('hex')}]
 const path=P+'/events',file=path+'/'+event.event_id+'/attachments/log'
 // Drop the transport after the server commits, before reading its response.
 const lost=request(url+'/api/v1'+path,{ca,method:'POST',headers:{authorization:'Bearer '+tokens.sender,'content-type':'application/json'}})
 lost.on('error',()=>{})
 lost.on('response',r=>r.destroy())
 lost.end(JSON.stringify(event))
 await until(async()=>(await api('admin',P+'/stats')).accepted===1)
 const retry=await api('sender',path,'POST',event)
 assert.ok(retry.receipt_id)
 await api('sender',path,'POST',{...event,event_id:'new'},429)
 assert.equal((await api('admin','/storage')).counters.rejected_project_quota,1)
 const partial=request(url+'/api/v1'+file,{ca,method:'PUT',headers:{authorization:'Bearer '+tokens.sender,'content-length':payload.length}})
 partial.on('error',()=>{})
 partial.write(payload.subarray(0,65536))
 await until(()=>readdirSync(join(data,'staging')).length)
 partial.destroy()
 await until(()=>!readdirSync(join(data,'staging')).length)
 await api('sender',file,'PUT',payload,507)
 assert.equal((await api('sender',path,'POST',event)).receipt_id,retry.receipt_id)
 await stop(srv)
 await start()
 assert.equal((await api('sender',path,'POST',event)).receipt_id,retry.receipt_id)
 await api('sender',file,'PUT',payload,201)
 await until(async()=>!(await api('admin',P+'/stats')).jobs)
 await api('admin',path+'/'+event.event_id+'/reprocess','POST',{})
 await stop(srv);await start()
 await until(async()=>!(await api('admin',P+'/stats')).jobs)
 const issues=(await api('admin',P+'/issues')).items
 assert.equal(issues.length,1);assert.equal(issues[0].count,1)
 assert.equal((await api('admin',P+'/stats')).accepted,1)
 await stop(srv)
 const down=spawnSync(exe,args('admin','doctor','--online'),{encoding:'utf8',windowsHide:true})
 assert.equal(JSON.parse(down.stdout).error.code,'unavailable')
 const ssl=process.platform==='win32'&&existsSync('C:/Program Files/Git/usr/bin/openssl.exe')?'C:/Program Files/Git/usr/bin/openssl.exe':'openssl'
 const cert=join(tmp,'expired.pem'),key=join(data,'key.pem')
 const dates=String(spawnSync(ssl,['x509','-help'],{windowsHide:true}).stderr).includes('-not_before')?
    ['-not_before','20200101000000Z','-not_after','20210101000000Z']:['-days','-1']
 execFileSync(ssl,['x509','-in',join(data,'cert.pem'),'-signkey',key,...dates,'-out',cert],{windowsHide:true})
 expired=createServer({key:readFileSync(key),cert:readFileSync(cert)},()=>assert.fail('invalid TLS accepted')).listen(0,'127.0.0.1')
 await once(expired,'listening')
 let out
 try {await promisify(execFile)(exe,['--json','--server','https://127.0.0.1:'+expired.address().port,'--ca',cert,'--token-file',keyfile('admin'),'doctor','--online'],{windowsHide:true})}
 catch(e){out=JSON.parse(e.stdout)}
 assert.equal(out?.error?.code,'certificate_expired')
 console.log('Faults passed: response lost, quota, partial upload, restart, replay, stopped service and expired certificate')
}finally{
 expired?.close()
 await stop(srv)
 rmSync(tmp,{recursive:true,maxRetries:5})
}
