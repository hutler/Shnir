// Real HTTPS, two client processes, isolated authority and disposable projects.
import assert from 'node:assert/strict'
import { spawn, execFileSync, spawnSync } from 'node:child_process'
import { readFileSync, mkdtempSync } from 'node:fs'
import { join, resolve } from 'node:path'

import { request } from 'node:https'
import { createServer } from 'node:net'
import { once } from 'node:events'
import { setTimeout as sleep } from 'node:timers/promises'

const exe=process.env.SHNIR_EXE?resolve(process.env.SHNIR_EXE):resolve('target',process.env.SHNIR_MODE||'debug','shnir'+(process.platform==='win32'?'.exe':''))
const tmp=mkdtempSync(resolve('target/qa-')),data=join(tmp,'data')
const reserve=createServer().listen(0,'127.0.0.1')
await once(reserve,'listening')
const host='127.0.0.1:'+reserve.address().port,url='https://'+host
reserve.close()
const base=['--data-dir',data,'--server',url,'--json']
export let srv,ca
const tokens={}
const keyfile=actor=>actor==='admin'?join(data,'admin.token'):join(tmp,actor+'.token')
const args=(actor,...cmd)=>[...base,...(actor?['--token-file',keyfile(actor)]:[]),...cmd]
const cli=(actor,...cmd)=>JSON.parse(execFileSync(exe,args(actor,...cmd),{windowsHide:true,encoding:'utf8',timeout:15000}))
const P='/projects/tide'
function api(actor,path,method='GET',body,status=200,extra={}){
  return new Promise((ok,fail)=>{
    const payload=Buffer.isBuffer(body)?body:body?Buffer.from(JSON.stringify(body)):undefined
    const headers={...actor?{Authorization:'Bearer '+tokens[actor]}:{},...payload?{'Content-Length':payload.length,'Content-Type':'application/json'}:{},...extra}
    const req=request(url+(path==='/mcp'?'':'/api/v1')+path,{ca,method,headers,timeout:10000},res=>{
      const chunks=[];res.on('data',c=>chunks.push(c));res.on('end',()=>{
        const bytes=Buffer.concat(chunks)
        try{
          const obj=res.headers['content-type']?.startsWith('application/json')?JSON.parse(bytes.toString()):bytes
          if(status===0)return ok({status:res.statusCode,obj})
          assert.equal(res.statusCode,status,method+' '+path+' '+res.statusCode+' '+(obj.error?.code||''))
          ok(path==='/mcp'?{...obj,session:res.headers['mcp-session-id']}:obj)
        }catch(e){fail(e)}
      })
    })
    req.on('timeout',()=>req.destroy(new Error('timeout')));req.on('error',fail);req.end(payload)
  })
}
async function start(...flags){
  srv=spawn(exe,args(null,'serve','--listen',host,...flags),{stdio:['ignore','ignore','inherit'],windowsHide:true})
  for(let n=0;n<100;n++){
    if(srv.exitCode!==null)throw Error('server startup '+srv.exitCode)
    try{await api(null,'/health/ready');return}catch{await sleep(100)}
  }
  throw Error('TLS ready timeout')
}
async function stop(c){if(c&&c.exitCode===null&&!c.signalCode){const done=once(c,'exit');c.kill();await done}}
async function until(fn){for(let n=0;n<100;n++){let result=await fn();if(result)return result;await sleep(70)}throw Error('condition timed out')}
export function init(){cli(null,'init');ca=readFileSync(join(data,'cert.pem'));tokens.admin=readFileSync(keyfile('admin'),'utf8')}
export {exe,tmp,data,url,keyfile,args,cli,P,api,stop,until,start,tokens}
