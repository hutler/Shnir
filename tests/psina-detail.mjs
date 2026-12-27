// Standalone denial suite. No product checkout, PSina account or persistent key.
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {once} from 'node:events'
import {createServer} from 'node:net'
import {request} from 'node:https'
import {bridge,scopes} from '../suite/bridge.mjs'
import {startWeb} from '../suite/web.mjs'

const openssl=process.platform==='win32'?'C:/Program Files/Git/usr/bin/openssl.exe':'openssl'
const pem=execFileSync(openssl,['req','-x509','-newkey','rsa:2048','-nodes','-days','1',
  '-subj','/CN=localhost','-addext','subjectAltName=IP:127.0.0.1','-keyout','-','-out','-'],
  {encoding:'utf8',stdio:['ignore','pipe','pipe']})
const cert=pem.slice(pem.indexOf('-----BEGIN CERTIFICATE-----'))
const key=pem.slice(0,pem.indexOf('-----BEGIN CERTIFICATE-----'))
const probe=createServer().listen(0,'127.0.0.1')
await once(probe,'listening')
const origin='https://127.0.0.1:'+probe.address().port
await new Promise(resolve=>probe.close(resolve))
const project='tide',installation='shnir-tide',subject='person',actor='artist'
const detail={object_type:'project',object_id:project,operation:'detail.read'}
const [summary,operator,raw]=scopes(project)
assert.ok(!scopes(project).some(s=>s.operation===detail.operation))
let assignments=[],mode='pilot',session,upstream=0,local=0
const accessToken='fixture',clientId='shnir-web'
const adapter=bridge({installation,project,async call(op){
  if(op==='resume')return {mode,actor}
  if(op==='sign-in')return {actor,source:'psina',session:'fixture-session'}
  if(op==='summary')return {items:[{severity:'error',count:1}]}
  local++
  throw Error('unexpected operation')
}})
await adapter.resume(actor,subject)
const site={installation,subject,project,clientId,local_id:actor,local_project:project,issuer:'https://accounts.example.org',
  client:{state:()=>({mode,assignments})},
  check:async(_,target)=>assignments.some(a=>a.operation===target.operation),
  async send(){upstream++;throw Error('machine grant must not be forwarded')},
  rp:{
    start:async()=>({url:'https://accounts.example.org/authorize'}),
    finish:async()=>({accessToken,claims:{azp:clientId,sub:subject,exp:Math.floor(Date.now()/1000)+120,sid:'fake'}}),
    userinfo:async()=>({sub:subject})
  }}
const close=await startWeb({site,origin,cert,key,adapter:{...adapter,async signIn(...args){
  session=await adapter.signIn(...args)
  return session
}}})
const send=(path,cookie='',body,from=origin)=>new Promise((resolve,reject)=>{
  const req=request(origin+path,{ca:cert,method:body?'POST':'GET',headers:{cookie,origin:from,'content-type':'application/json'}},res=>{
    let text=''
    res.on('data',v=>text+=v)
    res.on('end',()=>resolve({status:res.statusCode,cookie:res.headers['set-cookie']?.[0].split(';')[0],
      body:text?JSON.parse(text):null,location:res.headers.location,cache:res.headers['cache-control']}))
  })
  req.on('error',reject)
  req.end(body)
})
try{
  assert.equal((await send('/issues/synthetic')).status,401)
  assert.equal((await send('/capabilities')).body.detail,false)
  for(const rights of [[summary],[summary,operator],[summary,raw],[summary,operator,raw],[summary,operator,raw,detail]]){
    mode=rights.length===1?'pilot':'managed'
    assignments=rights.map((t,i)=>({...t,principal_id:subject,local_id:actor,local_project:project,
      project_id:project,request_id:String(i),version:1,expires_at:new Date(Date.now()+120000).toISOString()}))
    const flow=await send('/login')
    const result=await send('/callback?code=fixture',flow.cookie)
    assert.equal(result.status,303)
    const cookie=result.cookie
    assert.deepEqual((await send('/summary',cookie)).body,{items:[{severity:'error',count:1}]})
    for(const path of ['/issues','/events?project=tide','/evidence/lode','/evidence/smelter',
      '/api/v1/projects/tide/issues/known','/api/v1/projects/other/events/unknown']){
      const r=await send(path,cookie)
      assert.equal(r.status,403)
      assert.deepEqual(r.body,{error:'unsupported_operation',required:'detail.read'})
      assert.equal(r.location,undefined)
      assert.equal(r.cache,'no-store')
    }
    await assert.rejects(session.run('detail'),{code:'denied'})
    await assert.rejects(session.run('detail.read'),{code:'denied'})
    await assert.rejects(adapter.tool(site,'shnir_detail',{project},{}),{code:'denied'})
    const payload=Buffer.from(JSON.stringify({...detail,installation,project_id:project,action:'reserve',params:{}})).toString('base64url')
    assert.equal((await send('/machine/summary',cookie,JSON.stringify({payload,signature:'invalid'}))).status,403)
    assignments=[]
    assert.equal((await send('/summary',cookie)).status,403)
    assert.equal((await send('/issues/known',cookie)).status,403)
    let revoked=false,pulls=0
    site.rp.revoke=async token=>{assert.equal(token,accessToken);revoked=true}
    site.client.sync=async()=>{
      assert.equal(revoked,true)
      pulls++
      if(mode==='pilot')throw Error('offline')
    }
    for(const from of ['null','https://other.invalid']){
      assert.equal((await send('/logout',cookie,'{}',from)).status,403)
      assert.equal(revoked,false)
    }
    const out=await send('/logout',cookie,'{}')
    assert.deepEqual(out.body,{signed_out:true,revoked:true})
    assert.equal(pulls,mode==='pilot'?1:2)
    assert.equal((await send('/summary',cookie)).status,401)
  }
  assert.equal(local,0)
  assert.equal(upstream,0)
  console.log('PASS detail.read denied for five grant sets, forged assignment, revoked session, deep links and agents')
}finally{await close()}
