// Disposable browser hosts for the two real target adapters. Run only from
// the pinned issuer lab. No client secrets or data from this lab are exported.
import assert from 'node:assert/strict'
import {randomBytes,randomUUID} from 'node:crypto'
import {createServer} from 'node:https'
import {once} from 'node:events'
import {DatabaseSync} from 'node:sqlite'
import {join,resolve} from 'node:path'
import {pathToFileURL} from 'node:url'
import {readFileSync,writeFileSync,unlinkSync} from 'node:fs'
import {execFile,execFileSync} from 'node:child_process'
import {promisify} from 'node:util'
import {navigation} from '../suite/navigation.mjs'

const load=name=>import(pathToFileURL(resolve(name)))
const random=()=>randomBytes(32).toString('hex')
const root=name=>new URL(name.redirectUri).origin

// The two lab hosts share no cookies or tokens. Each keeps only the last
// browser of its own disposable installation and serves one registered issue.
async function portal({site,bind,tls,links,next,issue,name}){
  const origin=root(site),cookie='__Host-'+name+'=',flows=new Map()
  let session
  async function handle(req,res){
    const path=req.url
    assert.equal(req.method,'GET')
    assert.equal(req.headers.host,new URL(origin).host)
    const sid=req.headers.cookie?.split('; ').find(s=>s.startsWith(cookie))?.slice(cookie.length)
    const go=(location,value)=>{
      res.writeHead(303,{location,...value?{'Set-Cookie':cookie+value+'; Path=/; Secure; HttpOnly; SameSite=Lax'}:{}})
      res.end()
    }
    if(path==='/login'){
      const id=random(),flow=await site.rp.start()
      flows.set(id,flow)
      return go(flow.url,id)
    }
    if(path.startsWith('/callback?')){
      const flow=flows.get(sid)
      flows.delete(sid)
      const login=await site.rp.finish(flow,origin+path)
      const {iss,azp,sub,sid:clientSession,exp}=login.claims
      assert.ok(iss===site.issuer&&azp===site.clientId&&sub===site.subject&&clientSession)
      const person={kind:'human',clientId:azp,iss,sub,sid:clientSession,until:exp*1000,
        installation:site.installation,project:site.project,local:site.local_project}
      const id=random()
      session={id,reader:{...await bind(login),person,current:()=>session?.id===id}}
      return go('/',id)
    }
    assert.ok(session&&session.id===sid)
    if(path==='/'){
      res.setHeader('content-type','text/html')
      return res.end('<a href="'+next+'">Continue</a>')
    }
    assert.equal(path,'/linked/'+issue)
    const open=links.accept(name,issue,session.reader)
    const data=await open()
    assert.equal(session.id,sid)
    res.setHeader('content-type','application/json')
    res.end(JSON.stringify(data))
  }
  const server=createServer({cert:tls('cert'),key:tls('key')},(req,res)=>{
    res.setHeader('cache-control','no-store')
    res.setHeader('referrer-policy','no-referrer')
    res.setHeader('content-security-policy',"default-src 'none'; frame-ancestors 'none'")
    handle(req,res).catch(()=>res.writeHead(403).end('denied'))
  })
  server.listen(Number(new URL(origin).port),new URL(origin).hostname)
  await once(server,'listening')
  return {person:()=>session.reader.person,async close(){
    session=null
    const done=once(server,'close')
    server.close()
    server.closeAllConnections()
    await done
  }}
}

export async function linked({db,connect,suite,profile,issue,tls,web,card,cleanup,mark}){
  const {lodeServer,spare,bin}=await load('scripts/lode-server.mjs')
  const {seed,target}=await load('scripts/lode-depot.mjs')
  const {scope}=await load('adapters/lode/work.mjs')
  const {bridge}=await load('adapters/smelter/bridge.mjs')
  const store=await load('scripts/smelter-store.mjs')
  const {bindSmelterReader}=await load('product/scripts/psina-link.mjs')
  mark('depot')
  const source=await lodeServer(db,'a')
  cleanup.push(()=>source.close())
  await seed(source)
  // Advance the actual active branch, then read the earlier revision.
  const key=join(source.dir,'temporary-key'),cwd=join(source.dir,'advance')
  writeFileSync(key,source.admin,{flag:'wx',mode:0o600})
  const cli=async(cwd,...args)=>(await promisify(execFile)(bin('lode'),['--json',...args],{cwd,windowsHide:true,timeout:30000,
    stdio:'pipe',env:{...process.env,LODE_CONFIG_DIR:join(source.dir,'advance-config'),LODE_SERVER:source.upstream,
      LODE_TOKEN_FILE:key,LODE_PROXY:''}})).stdout
  try{
    await cli(source.dir,'checkout','game',cwd)
    writeFileSync(join(cwd,'next.txt'),'r3')
    await cli(cwd,'commit','-A','-m','advance HEAD')
  }finally{unlinkSync(key)}
  assert.equal((await source.api('/depots/game/revisions/3',{token:source.admin})).status,200)
  const sql=new DatabaseSync(join(source.dir,'meta.db'),{readOnly:true})
  const depot_id=Number(sql.prepare("SELECT id FROM depot WHERE name='game' AND deleted_at IS NULL").get().id)
  sql.close()
  const rev={object_type:'revision',object_id:'rev2',operation:'revision.read'}
  const lode=await connect({peerName:'b',installation:source.installation,local_id:source.local_id,
    local_project:'game',prove:source.prove,adapter:source.adapter,targets:[rev],
    redirectUri:'https://127.0.0.3:'+await spare()+'/callback'})
  lode.loginTarget=lode.targets[0]
  await lode.setMode('pilot')
  await lode.grant(rev)
  const selection={...target,installation_id:lode.installation,depot_id}
  const map=pin=>scope({adapter:source.adapter,installation:lode.installation,project:lode.project,
    send:lode.send,objects:new Map([['rev2',pin]]),executors:new Map()})
  const ls=await source.adapter.signIn(lode,await lode.login())
  const {object_id}=await map(selection).read(ls.token,'rev2',selection)
  const pin={...selection,object_id},work=map(pin)
  mark('smelter_seed')
  // The upstream seed hard-codes config_hash="test", which cannot be retried.
  // Resolve its empty-source plan through the real validator in the test
  // fixture only. Refuse any working tree except our disposable checkout.
  const file='product/crates/smelter/src/server/channels/tests.rs'
  assert.equal(resolve('product'),resolve(import.meta.dirname,'../target/psina/product'))
  execFileSync('git',['-C','product','diff','--quiet','HEAD','--'])
  const before=readFileSync(file,'utf8')
  const submit='.submit_project(&mut tx, plan, Some(project), true)'
  assert.equal(before.split(submit).length,2)
  let data
  try{
    writeFileSync(file,before.replace(submit,'.submit_project(&mut tx, crate::config::resolve_plan(plan)?, Some(project), true)'))
    data=store.seed(db.root)
  }finally{writeFileSync(file,before)}
  const host=store.launch(data.root)
  cleanup.push(()=>host.close())
  const project='tide',installation='smelter',code=random()
  const qa={object_type:'channel',object_id:'qa',operation:'channel.package'}
  const runs={object_type:'project',object_id:project,operation:'runs.read'}
  const retry={...runs,operation:'build.retry'}
  const accounts=new Map([['art',{project,digest:store.hash(code),rights:[runs.operation,qa.operation,retry.operation],channels:['qa']}]])
  const adapter=bridge({installation,accounts,call:host.call})
  const sm=await connect({peerName:'c',installation,kind:'smelter',local_id:'art',local_project:project,adapter,
    targets:[runs,qa,retry],prove:()=>adapter.identify(code),redirectUri:'https://127.0.0.1:'+await spare()+'/callback'})
  assert.equal(new Set([web,profile.issuer,root(lode),root(sm)].map(s=>new URL(s).hostname)).size,4)
  await sm.setMode('pilot')
  await sm.setMode('managed')
  await sm.grant()
  const smSession=await adapter.signIn(sm,await sm.login())
  const head=await smSession.run('head',{channel:'qa'})
  const rows=await smSession.run('runs',{offset:0,limit:10})
  const original=rows.items.find(item=>item.run===head.run&&item.attempt===head.attempt)
  assert.ok(original)
  mark('smelter_retry')
  const retried=await smSession.run('retry',{pipeline:original.pipeline,request_id:randomUUID()})
  assert.ok(retried.pipeline&&retried.pipeline!==original.pipeline)
  for(const [name,site] of [['lode',lode],['smelter',sm]]){
    const entry=profile.installations.find(i=>i.product===name)
    suite[name].origin=root(site)
    Object.assign(entry,{origin:root(site),installation_id:site.installation,client_id:site.clientId})
    if(name==='lode')entry.projects[0].depot_id=depot_id
    else entry.product_version='1.4.1'
  }
  const {depot,...coord}=pin
  const record={...card,lode:{...coord,local_project:depot,project_id:project},
    smelter:{installation_id:installation,local_project:project,project_id:project,pipeline_id:original.pipeline,
      run_id:head.run,attempt_id:head.attempt,path:head.path,size:head.size,sha256:head.sha256},
    channel:{name:'qa',assignment_id:head.event}}
  mark('bindings')
  const links=navigation(suite,profile,[record])
  for(const [name,patch] of [['smelter',{project_id:'other'}],['lode',{installation_id:'other'}],
    ['lode',{depot_id:depot_id+1}]]){
    const changed={...record,[name]:{...record[name],...patch}}
    assert.throws(()=>navigation(suite,profile,[changed]),{code:'binding_mismatch'})
  }
  const attempt=bindSmelterReader({session:smSession,installationId:installation,projectId:project,localProject:project})
  const {path,size,sha256,...build}=record.smelter
  await assert.rejects(attempt.download({schema_version:1,...build,channel:record.channel,
    artifact:{path,size,sha256:store.hash('different')}},()=>assert.fail()),{code:'stale_reference'})
  const wrong={...pin,object_id:store.hash('different')}
  await assert.rejects(map(wrong).read(ls.token,'rev2',wrong))
  let duringRead
  const lp=await portal({site:lode,links,tls,issue,name:'lode',next:root(sm)+'/login',async bind(login){
    const {token}=await source.adapter.signIn(lode,login)
    return {async revision(selection){
      const observed=await work.read(token,'rev2',selection)
      if(duringRead){
        const change=duringRead
        duringRead=null
        await change()
      }
      return observed
    }}
  }})
  cleanup.push(lp.close)
  const sp=await portal({site:sm,links,tls,issue,name:'smelter',next:web+'/card/'+issue,async bind(login){
    const session=await adapter.signIn(sm,login)
    return {smelter:bindSmelterReader({session,installationId:installation,projectId:project,localProject:project}),
      head:channel=>session.run('head',{channel})}
  }})
  cleanup.push(sp.close)
  return {links,async browser(page){
    mark('linked_login')
    await page.goto(root(lode)+'/login')
    await page.locator('a').click()
    await page.locator('a').click()
    const cardURL=web+'/card/'+issue
    await page.waitForURL(cardURL)
    await page.locator('a[href$="/open/lode"]').waitFor()
    const hosts=[[web,'__Host-shnir-psina'],[profile.issuer,'__Host-psina'],
      [root(sm),'__Host-smelter'],[root(lode),'__Host-lode']]
    const values=new Set()
    for(const [url,key] of hosts){
      const cookies=await page.context().cookies(url)
      assert.equal(cookies.length,1)
      const c=cookies[0]
      assert.ok(c.name===key&&c.secure&&c.httpOnly&&c.domain===new URL(url).hostname)
      values.add(c.value)
    }
    assert.equal(values.size,4)
    assert.equal(lp.person().sub,sp.person().sub)
    assert.notEqual(lp.person().sid,sp.person().sid)
    const visit=async(name,status)=>{
      mark(name+'_'+status)
      const url=root(name==='lode'?lode:sm)+'/linked/'+issue
      const response=page.waitForResponse(r=>r.url()===url)
      await page.locator('a[href$="/open/'+name+'"]').click()
      const r=await response
      assert.equal(r.status(),status)
      assert.equal(r.headers()['cache-control'],'no-store')
      if(status===200){
        const result=await r.json()
        for(const [key,value] of Object.entries(record[name]))assert.equal(result[key],value)
        if(name==='lode')assert.equal(Buffer.from(result.prefix_base64,'base64').toString(),'Environment\n')
        const replay=await page.reload()
        assert.equal(replay.status(),403)
      }else assert.equal(await r.text(),'denied')
      await page.goto(cardURL)
    }
    await visit('smelter',200)
    await visit('lode',200)
    writeFileSync(key,source.admin,{flag:'wx',mode:0o600})
    try{
      mark('lode_acl')
      const rule=JSON.parse(await cli(source.dir,'admin','acl','add','deny','read','user:'+source.userName,
        '--depot','game','--branch','main','--path',target.path))
      await visit('lode',403)
      await cli(source.dir,'admin','acl','remove',String(rule.id))
      await visit('lode',200)
    }finally{unlinkSync(key)}
    await sm.revoke(qa)
    await visit('smelter',403)
    await visit('lode',200)
    duringRead=()=>lode.revoke(rev,{offline:true})
    await visit('lode',403)
    assert.equal(duringRead,null)
    await visit('lode',403)
    await lode.sync()
    await lode.setMode('standalone')
    await sm.setMode('standalone')
    data.checkHistory()
  }}
}
