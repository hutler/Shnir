// End-to-end publisher import and two independent mutual TLS consumers.
// The target sessions below are fixtures, not a Desk or Smelter UI sign-off.
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {X509Certificate,randomUUID} from 'node:crypto'
import {once} from 'node:events'
import {readFileSync,writeFileSync,rmSync} from 'node:fs'
import {createServer} from 'node:net'
import {join} from 'node:path'
import {pathToFileURL} from 'node:url'
import {get} from 'node:https'
import {startWeb} from '../suite/web.mjs'
import {digest,validate} from '../suite/profile.mjs'
import {gateway} from '../suite/gateway.mjs'
import {peer} from '../suite/peer.mjs'
import {cli,init,start,stop,srv,until,keyfile,data,tmp,exe} from './live.mjs'

const file=name=>join(tmp,name)
const save=(name,body)=>{writeFileSync(file(name),body);return file(name)}
const json=(name,v)=>save(name,JSON.stringify(v))
const sample=name=>JSON.parse(readFileSync('examples/'+name+'.json'))
const openssl=process.platform==='win32'?'C:/Program Files/Git/usr/bin/openssl.exe':'openssl'
const ssl=(...args)=>execFileSync(openssl,args,{cwd:tmp,windowsHide:true,stdio:'pipe'})
function credentials(name,server=false){
  ssl('req','-new','-newkey','rsa:2048','-nodes','-subj','/CN='+name,'-out',name+'.csr','-keyout',name+'.key')
  save(name+'.ext',server?'subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth':'extendedKeyUsage=clientAuth')
  ssl('x509','-req','-days','1','-in',name+'.csr','-out',name+'.crt','-CA','root.crt',
    '-CAkey','root.key','-CAcreateserial','-extfile',name+'.ext')
  const cert=readFileSync(file(name+'.crt'))
  return {cert,key:readFileSync(file(name+'.key')),pin:digest(new X509Certificate(cert).raw)}
}
async function localOrigin(){
  const probe=createServer().listen(0,'127.0.0.1')
  await once(probe,'listening')
  const origin='https://127.0.0.1:'+probe.address().port
  await new Promise(resolve=>probe.close(resolve))
  return origin
}
// Exercise the installed HTTPS routes. Only the identity provider and target
// ACL are fixtures. Optionally run the actual Desk handler from a trusted checkout.
async function browser(origin,navigation,src,card,reader,source,product){
  const {iss:issuer,sub,sid,until,installation,clientId,project,local:local_project}=src
  const site={issuer,installation,clientId,project,local_project,rp:{
    start:async()=>({url:issuer}),finish:async()=>({claims:{exp:Math.floor(until/1000),sub,sid}})}}
  let allowed=true
  const adapter={details:true,signIn:async()=>({canDetail:true,detailOnly:true,run:async(op,arg)=>{
    assert.ok(allowed&&op==='detail'&&arg.issue===card.issue_id)
    return card
  }})}
  const close=await startWeb({site,adapter,origin,navigation,
    cert:readFileSync(file('server.crt')),key:readFileSync(file('server.key'))})
  try{
    let cookie=''
    const fetch=async(path,headers={})=>{
      const req=get(origin+path,{ca:readFileSync(file('root.crt')),agent:false,headers:{cookie,...headers}})
      const [res]=await once(req,'response')
      if(res.headers['set-cookie']?.length)cookie=res.headers['set-cookie'][0].split(';')[0]
      assert.equal(res.headers['cache-control'],'no-store')
      let body=''
      for await(const part of res)body+=part
      return {code:res.statusCode,location:res.headers.location,body}
    }
    const path='/issues/'+card.issue_id
    assert.equal((await fetch('/card/'+card.issue_id)).location,issuer)
    assert.equal((await fetch('/callback?code=fixture')).code,303)
    assert.deepEqual(JSON.parse((await fetch(path)).body),{...card,related:true,targets:['lode','smelter']})
    const open=()=>fetch(path+'/open/lode',{'sec-fetch-site':'same-origin','sec-fetch-mode':'navigate'})
    assert.equal((await fetch(path+'/open/lode')).code,403)
    const go=async()=>{
      const redirect=await open()
      assert.equal(redirect.code,303)
      const id=redirect.location.split('/').pop()
      assert.equal(redirect.location,product.origin+'/linked/'+id)
      return id
    }
    const grant=await source.accept(await go(),reader)
    assert.equal(await grant.confirm(),true)
    if(process.env.SHNIR_DESK_HOST){
      const {deskHost}=await import(pathToFileURL(process.env.SHNIR_DESK_HOST))
      const {installation_id,local_project:depot,branch,depot_id,revision,path,object_id}=grant.locator
      const pin={installation_id,depot,branch,depot_id,revision,path,object_id}
      const site={issuer,installation:installation_id,clientId:reader.clientId,project,local_project:depot}
      const host=deskHost({origin:product.origin,site,peer:source,revisions:new Map([['file',pin]]),
        adapter:{signIn:async()=>({token:'test'}),whoami:async()=>true},
        work:{read:async()=>({...pin,size:7,prefix_base64:Buffer.from('fixture').toString('base64')})}})
      await host.gatewayAdapter.signIn(site,{claims:{iss:issuer,sub,sid:reader.sid,
        exp:Math.floor(reader.until/1000),azp:reader.clientId}})
      const id=await go()
      const req={method:'POST',url:'/linked/'+id,headers:{authorization:'Bearer test',host:new URL(product.origin).host}}
      const res={setHeader(){},end(body){this.body=body},writeHead(status){this.status=status;return this}}
      await host.handle(req,res)
      assert.deepEqual(JSON.parse(res.body),{v:1,id,...grant.locator,size:7,prefix_base64:'Zml4dHVyZQ=='})
      await host.handle(req,res)
      assert.equal(res.status,403)
      console.log('PASS Desk host POST and replay with fixture session and revision reader')
    }
    allowed=false
    await assert.rejects(grant.confirm(),{code:'denied'})
    assert.equal((await open()).code,403)
  }finally{await close()}
}
async function setup(){
  init()
  await start()
  cli('admin','projects','create','tide','QA')
  for(const name of ['publisher','reader'])cli('admin','token','issue','tide',name,name,'--out',keyfile(name))
  const plan=sample('smelter/plan'),report=sample('smelter/report')
  const {attempt_id,run_id,job_id}=report
  const image='tide test package',sha256=digest(image)
  const first={event:'build',version:1,package:'game.bin',sha256}
  const log=[first,{event:'result',status:'failed'}].map(row=>JSON.stringify(row)).join('\n')
  const artifacts=Object.entries({'game.bin':image,'game.jsonl':log}).map(([path,value])=>{
    save(path,value)
    return {path,size:Buffer.byteLength(value),sha256:digest(value),attempt_id,run_id,job_id}
  })
  plan.plan.sources=[{kind:'lode',path:'src',branch:'main',url:'https://lode.example.org/game',revision:'2'}]
  plan.runs[0].created_at=Date.now()
  json('plan.json',plan)
  json('report.json',{...report,dump:null,result:{status:'failed'},build:{...first,size:image.length,engine:'tide'}})
  json('artifacts.json',artifacts)
  json('channel.json',{attempt_id,run_id,sha256,channel:'qa'})
  const result=cli('publisher','import','smelter','tide',tmp,'--instance','lab')
  assert.ok(result.build_id&&result.event_id)
  await until(()=>!cli('admin','stats','tide').jobs)
  const event=cli('reader','events','show','tide',result.event_id)
  const issue=cli('reader','issues','show','tide',event.issue_id)
  assert.equal(event.build.ci.attempt_id,attempt_id)
  ssl('req','-x509','-newkey','rsa:2048','-nodes','-days','1','-subj','/CN=Gateway Lab',
    '-addext','basicConstraints=critical,CA:TRUE','-out','root.crt','-keyout','root.key')
  credentials('server',true)
  const lode=credentials('source'),smelter=credentials('build')
  const origin=await localOrigin()
  const suite=sample('suite'),profile=sample('psina')
  suite.shnir.origin=profile.installations.find(i=>i.product==='shnir').origin=await localOrigin()
  profile.installations[0].product_version='1.4.1'
  profile.installations.find(i=>i.product==='shnir').capabilities=['detail.read']
  const {products,issuer}=validate(suite,profile)
  const binding={issuer,project_id:'tide',shnir:'crash-a',lode:'source-a',smelter:'ci-a'}
  const row={build_id:result.build_id,issue_revision:issue.revision,pipeline_id:plan.pipeline_id,
    channel:{name:'qa',assignment_id:randomUUID()},
    source:{depot_id:17,revision:2,path:'Content/Environment/rock.txt',object_id:digest('fixture')}}
  const catalog={version:1,binding,builds:[row]}
  const config={data,suite:json('suite',suite),profile:json('profile',profile),
    suite_sha256:digest(JSON.stringify(suite)),profile_sha256:digest(JSON.stringify(profile)),
    navigation:{version:1,origin,bind:'127.0.0.1',ca:file('root.crt'),cert:file('server.crt'),key:file('server.key'),
      peers:{lode:lode.pin,smelter:smelter.pin},catalog:json('catalog',catalog),catalog_sha256:digest(JSON.stringify(catalog))}}
  const card={issue_id:event.issue_id,revision:issue.revision,project_id:'tide',local_project:'tide',installation_id:'crash-a'}
  const person=({client_id,installation_id,local_project})=>({kind:'human',iss:issuer,sub:'artist',sid:randomUUID(),
    until:Date.now()+240000,installation:installation_id,clientId:client_id,project:'tide',local:local_project})
  const src=person(products.shnir),reader=person(products.lode),builder=person(products.smelter)
  const client=(name,identity)=>peer({origin,name,ca:readFileSync(file('root.crt')),...identity})
  assert.equal(gateway({...config,navigation:false},suite,profile),null)
  const single={...catalog,builds:[{...row,channel:null}]}
  const one={...config.navigation,peers:{lode:lode.pin},catalog:json('one',single),catalog_sha256:digest(JSON.stringify(single))}
  const isolated=gateway({...config,navigation:one},suite,profile)
  assert.deepEqual(isolated.names,['lode'])
  await assert.rejects(isolated.launch('smelter',event.issue_id,src,async()=>card,()=>true),{code:'unsupported_operation'})
  const old=structuredClone(profile)
  old.installations[0].product_version='1.3.1'
  assert.throws(()=>gateway(config,suite,old),{code:'unsupported_operation'})
  const insecure={...config.navigation,peers:{lode:lode.pin,smelter:lode.pin}}
  assert.throws(()=>gateway({...config,navigation:insecure},suite,profile))
  for(const patch of [{issue_revision:issue.revision+1},{build_id:'0'.repeat(64)},
    {source:{...row.source,depot_id:18}},{source:{...row.source,revision:3}},{url:'https://other.invalid'}]){
    const bad={...catalog,builds:[{...row,...patch}]}
    const navigation={...config.navigation,catalog:json('bad',bad),catalog_sha256:digest(JSON.stringify(bad))}
    assert.throws(()=>gateway({...config,navigation},suite,profile))
  }
  const route=gateway(config,suite,profile)
  const owner=json('owner',{...config,binary:exe,binary_sha256:digest(readFileSync(exe)),actor:'reader'})
  const diag=JSON.parse(execFileSync(process.execPath,['suite/main.mjs','joint',owner],{encoding:'utf8'}))
  assert.ok(diag.ok&&diag.next==='prove'&&!diag.data.linked&&!diag.data.joint&&!diag.data.online_checked)
  assert.deepEqual(diag.data.navigation,route.diagnostics)
  assert.ok(!JSON.stringify(diag).includes(row.build_id))
  assert.ok(route.has(card)&&!route.has({...card,revision:issue.revision+1}))
  const close=await route.start()
  try{
    let granted=true,active=true
    const launch=async name=>{
      const location=await route.launch(name,event.issue_id,src,async()=>{
        if(!granted)throw Error('private upstream details')
        return card
      },()=>active)
      assert.ok(location.startsWith(products[name].origin+'/linked/')&&!location.includes(event.issue_id))
      const id=location.split('/').pop()
      assert.match(id,/^[a-f0-9]{32}$/)
      return id
    }
    const denied=promise=>assert.rejects(promise,{code:'denied',message:'denied'})
    const source=client('lode',lode),build=client('smelter',smelter)
    await browser(suite.shnir.origin,route,src,card,reader,source,products.lode)
    const id=await launch('lode')
    await denied(client('lode',smelter).accept(id,reader))
    await denied(client('lode',credentials('unexpected')).accept(id,reader))
    for(const patch of [{sub:'other'},{clientId:src.clientId},{sid:src.sid},{kind:'agent'},{kind:'service'},
      {project:'other'},{installation:'other'},{until:0}]){
      await denied(source.accept(id,{...reader,...patch}))
    }
    const view=await source.accept(id,reader)
    assert.equal(view.locator.object_id,row.source.object_id)
    assert.equal(view.locator.revision,2)
    assert.equal(await view.confirm(),true)
    await denied(source.accept(id,reader))
    granted=false
    await denied(view.confirm())
    granted=true
    await denied(view.confirm())
    const ticket=await launch('smelter')
    const attempts=await Promise.allSettled([build.accept(ticket,builder),build.accept(ticket,builder)])
    assert.equal(attempts.filter(x=>x.status==='rejected').length,1)
    const grant=attempts.find(x=>x.status==='fulfilled').value
    assert.deepEqual(grant.channel,row.channel)
    assert.deepEqual(grant.locator,{installation_id:'ci-a',project_id:'tide',local_project:'tide',
      pipeline_id:plan.pipeline_id,run_id,attempt_id,path:'game.bin',size:image.length,sha256})
    assert.equal(await grant.confirm(),true)
    active=false
    await denied(grant.confirm())
    active=true
    const current=await source.accept(await launch('lode'),reader)
    save('catalog','{}')
    await denied(current.confirm())
    assert.throws(()=>route.has(card),{code:'trust_mismatch'})
  }finally{await close()}
}

try{
  await setup()
  console.log('PASS real Shnir import, separate TLS consumers, identity and version pins, replay, logout, stale catalog')
}finally{
  await stop(srv)
  rmSync(tmp,{recursive:true,maxRetries:5})
}
