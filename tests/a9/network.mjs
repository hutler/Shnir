// Measure upstream TLS bytes by replaying a private copy through a counting TCP relay.
import {createServer,connect} from 'node:net'
import {once} from 'node:events'
import {cpSync,readFileSync,rmSync,readdirSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {execFile} from 'node:child_process'
import {setTimeout as sleep} from 'node:timers/promises'
import {promisify} from 'node:util'
import assert from 'node:assert/strict'
import {cli,init,start,stop,srv,url,tmp,data,keyfile,api,P} from '../live.mjs'

const dir=resolve(process.argv[2])
const runs=JSON.parse(readFileSync(join(dir,'runs.json')))
let bytes=0
const relay=createServer(socket=>{
 const backend=connect(Number(new URL(url).port),'127.0.0.1')
 socket.on('data',chunk=>{bytes+=chunk.length})
 socket.on('error',()=>backend.destroy())
 backend.on('error',()=>socket.destroy())
 socket.pipe(backend).pipe(socket)
})
try{
 init();await start()
 cli('admin','projects','create','tide','QA')
 cli('admin','token','issue','tide','reporter','ingest','--trusted-sessions','--out',keyfile('reporter'))
 relay.listen(0,'127.0.0.1')
 await once(relay,'listening')
 let total=0
 for(const {mode,run} of runs){
   const queue=join(tmp,mode+run)
   if(mode==='control')continue
   cpSync(join(dir,mode+run),queue,{recursive:true})
   const expected=readdirSync(queue,{recursive:true}).filter(v=>v.endsWith('.event')).length
   // Preserve the server's normal per-key burst allowance between offline launches.
   await sleep(1000)
   const before=bytes
   const result=await promisify(execFile)(resolve('target/release/shnir-reporter.exe'),[
     '--server','https://127.0.0.1:'+relay.address().port,'--ca',join(data,'cert.pem'),
     '--token-file',keyfile('reporter'),'--wait-seconds','10','--project','tide','--queue',queue],{timeout:30000,windowsHide:true})
   const report=JSON.parse(result.stdout)
   assert.equal(report.status,'drained')
   assert.equal(report.sent,expected)
   total+=report.sent
   const rate=(bytes-before)/120
   console.log(JSON.stringify({run,events:expected,tls_bytes:bytes-before,upper_bytes_per_sec:rate}))
   assert.ok(rate<=10*1024)
 }
 assert.equal((await api('admin',P+'/stats')).accepted,total)
 assert.equal(runs.length,10)
}finally{
 relay.close()
 await stop(srv)
 rmSync(tmp,{recursive:true,maxRetries:5})
}
