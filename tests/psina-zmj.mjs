// Run from the pinned issuer tree. Every service, user and credential is disposable.
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {createHash,randomUUID,X509Certificate} from 'node:crypto'
import {mkdtempSync,readFileSync,writeFileSync} from 'node:fs'
import {createRequire} from 'node:module'
import {join,resolve} from 'node:path'
import {pathToFileURL} from 'node:url'
import {scopes} from '../suite/bridge.mjs'
import {supervise} from '../suite/channel.mjs'
import {instance,connect as restore,libraries} from '../suite/runtime.mjs'
import {startWeb} from '../suite/web.mjs'
import {validate} from '../suite/profile.mjs'

const load=name=>import(pathToFileURL(resolve(name)).href)
const revision=execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8'}).trim()
let stage='pin'
async function main(){
  assert.equal(revision,'d4c8b6096e3a15ff32430335ae302ee05a1e6a3a')
  const {withDetailProduct}=await load('tests/shnir-detail/lab.mjs')
  const {inspect,seed}=await load('scripts/shnir-lab.mjs')
  const {exchange}=await load('scripts/account-lab.mjs')
  const {spare}=await load('scripts/lode-server.mjs')
  const libs=await libraries(process.cwd())
  const {chromium}=createRequire(resolve('package.json'))('playwright-core')
  stage='disposable_lab'
  await withDetailProduct(async({lab,db,artists,owner:labOwner,connect})=>{
    const project='tide',installation='shnir-tide',actor='artist',artist=artists.a
    const owner={actor,subject:artist.id},targets=scopes(project,true)
    const [summary,,,detail]=targets
    const data=mkdtempSync(join(db.root,'shnir-046-'))
    const f=await seed(data)
    const issueFor=p=>inspect(data,'SELECT issue FROM events WHERE project=? AND id=?',p,
      p===project?f.files.event:f.northEvent.event)[0].issue
    const issue=issueFor(project),foreign=issueFor('north')
    assert.ok(issue!==foreign&&/^[a-f0-9]{32}$/.test(issue))
    const tls=name=>readFileSync(join(db.root,'tls',name+'.pem'))
    const cert=tls('cert'),key=tls('key')
    for(const name of ['cert','key'])writeFileSync(join(data,name+'.pem'),tls(name),{flag:'wx',mode:0o600})
    const listen='127.0.0.1:'+await spare(),web='https://127.0.0.2:'+await spare()
    const archive=async value=>{
      const r=await exchange('https://'+listen+'/api/v1/projects/tide',lab.ca,'PATCH',
        {Authorization:'Bearer '+f.admin,'Content-Type':'application/json'},JSON.stringify({archived:value}))
      assert.equal(r.status,200)
    }
    const binary=resolve(process.env.SHNIR_NEW,'target/debug',process.platform==='win32'?'shnir.exe':'shnir')
    const ch=supervise(binary,data,listen)
    let active,browser,close
    try{
      stage='registration'
      const json=name=>JSON.parse(readFileSync(new URL('../examples/'+name+'.json',import.meta.url)))
      const suite=json('suite'),profile=json('psina')
      const entry=profile.installations.find(i=>i.product==='shnir')
      suite.shnir.origin=web
      Object.assign(entry,{origin:web,installation_id:installation,capabilities:['detail.read']})
      profile.issuer=lab.base
      // During initial linking the issuer has not allocated its OIDC client yet.
      const {adapter}=instance({project_id:project,products:{shnir:{
        installation_id:installation,local_project:project,capabilities:entry.capabilities}}},owner,ch.call)
      const site=await connect({installation,kind:'shnir',local_project:project,local_id:actor,
        redirectUri:web+'/callback',targets,adapter,prove:()=>adapter.identify(f.operator),
        inventory:{authorship:[actor]}})
      await site.setMode('pilot')
      await site.setMode('managed')
      await site.grant(detail)
      const login=await site.login()
      assert.equal(await site.check(login.accessToken,detail),true)
      for(const t of targets.slice(0,3))assert.equal(await site.check(login.accessToken,t),false)
      stage='machine_refusal'
      const {createSigner}=await load('examples/adapter/proof.mjs')
      for(const [kind,person] of [['agent',artist],['service',labOwner]]){
        const signer=createSigner()
        const register=await person.client.post('machine',{action:'register',kind,
          owner:artist.id,public_key:signer.public_key})
        assert.equal(register.status,200)
        const {executor_id,version,challenge}=register.body
        const proof=signer.sign({action:'prove-key',installation,executor_id,version,challenge})
        assert.equal((await site.send({action:'machine',proof})).ok,true)
        const request={action:'issue',executor_id,version,targets:[{...detail,installation,
          project_id:project,params:{},max_uses:1,seconds:60}],confirm:true,idempotency_key:randomUUID()}
        assert.equal((await person.client.post('machine',request)).status,403)
      }
      stage='restore'
      entry.client_id=site.clientId
      const p=validate(suite,profile)
      const send=libs.createTransport({origin:lab.adapterBase,installation,ca:lab.ca,cert:tls('a-cert'),key:tls('a-key')})
      let offline=false,hold=null
      // Pause after the real Rust read, without replacing either authorization decision.
      const call=async(op,args)=>{
        const value=await ch.call(op,args)
        if(op==='detail'&&hold){
          const barrier=hold
          hold=null
          barrier.ready.resolve()
          await barrier.resume.promise
        }
        return value
      }
      site.stopAdapter()
      const current=instance(p,owner,call)
      const reconnect=()=>restore(current,p,{...libs,send:body=>{if(offline)throw Error('offline');return send(body)},
        ca:lab.ca,clientSecret:site.clientSecret,stateFile:join(db.root,'shnir-a.sqlite'),verifyRecovery:async()=>false})
      active=await reconnect()
      const sign=(site,creds)=>current.adapter.signIn(site,creds)
      const deny=p=>assert.rejects(p,{code:'denied'})
      stage='wrong_subject_or_client'
      for(const kind of ['agent','service'])await deny(sign(active,{...login,kind}))
      for(const patch of [{installation:'other'},{project:'north'},{local_project:'north'},{clientId:'other'}])
        await deny(sign({...active,...patch},login))
      for(const patch of [{sub:artists.b.id},{azp:'other'},{aud:'other'},{iss:'https://other.invalid'}])
        await deny(sign(active,{...login,claims:{...login.claims,...patch}}))
      await deny(sign(active,await site.login(artists.b)))
      await deny(current.adapter.tool(active,'shnir_detail',{project,issue},{}))
      stage='authorized_read'
      const auth=await sign(active,login)
      assert.equal(auth.detailOnly,true)
      const card=await auth.run('detail',{issue})
      assert.deepEqual(Object.keys(card).sort(),['installation_id','project_id','local_project','issue_id',
        'kind','status','severity','count','revision','first_seen','last_seen'].sort())
      assert.equal(card.installation_id,installation)
      assert.equal(card.project_id,project)
      assert.equal(card.local_project,project)
      assert.equal(card.issue_id,issue)
      assert.equal(card.kind,'error')
      assert.equal(card.severity,'error')
      assert.ok(card.count>=1&&card.last_seen>=card.first_seen)
      await deny(auth.run('detail',{issue:foreign}))
      await deny(auth.run('detail',{issue,project:'north'}))
      await deny(auth.run('summary'))
      await deny(auth.run('export'))
      await deny(auth.run('search',{q:'error'}))

      stage='browser'
      close=await startWeb({site:active,adapter:current.adapter,origin:web,cert,key})
      const pin=createHash('sha256').update(new X509Certificate(cert).publicKey.export({
        format:'der',type:'spki'})).digest('base64')
      browser=await chromium.launch({channel:'chrome',headless:true,
        args:['--ignore-certificate-errors-spki-list='+pin,'--no-proxy-server']})
      const context=await browser.newContext()
      const name='__Host-psina',pair=artist.client.cookie
      assert.ok(pair.startsWith(name+'='))
      await context.addCookies([{name,value:pair.slice(name.length+1),url:lab.base+'/',
        secure:true,httpOnly:true,sameSite:'Lax'}])
      const page=await context.newPage()
      page.setDefaultTimeout(12000)
      await page.goto(web+'/login',{waitUntil:'commit'})
      await page.waitForURL(web+'/card')
      const Cookie=(await context.cookies(web)).map(c=>c.name+'='+c.value).join('; ')
      const read=async(path,status)=>{
        const r=await exchange(web+path,lab.ca,'GET',{Cookie})
        assert.equal(r.status,status)
        assert.equal(r.headers['cache-control'],'no-store')
        for(const secret of [f.files.marker,f.files['private-dump'],f.files['private-log'],f.northEvent.marker,
          login.accessToken,artist.id,'content_base64','attachment','private-dump','exception','stacktrace','screenshot']){
          assert.ok(!r.raw.includes(secret))
        }
        if(status===403)assert.ok(!r.raw.includes(issue)&&!r.raw.includes(foreign))
        return JSON.parse(r.raw)
      }
      const path='/issues/'+issue
      stage='web_isolation'
      assert.deepEqual(await read(path,200),card)
      for(const url of ['/summary','/export','/search?severity=error','/issues/'+foreign,
        path+'?project=north','/api/v1/projects/north/issues/'+issue,'/evidence/lode','/evidence/smelter',
        '/api/v1/projects/tide/events/synthetic/attachments/private-dump'])await read(url,403)
      stage='local_denial'
      await archive(true)
      try{
        await read(path,403)
        await deny(sign(active,login))
      }finally{await archive(false)}
      assert.deepEqual(await read(path,200),card)
      offline=true
      await read(path,403)
      offline=false
      stage='revoke_in_flight'
      const barrier={ready:Promise.withResolvers(),resume:Promise.withResolvers()}
      hold=barrier
      const pending=read(path,403)
      try{
        await Promise.race([barrier.ready.promise,pending.then(()=>assert.fail('read not held'))])
        await site.revoke(detail,{offline:true})
      }finally{barrier.resume.resolve()}
      await pending
      await read(path,403)
      await deny(auth.run('detail',{issue}))
      stage='regrant'
      active.client.close()
      active=null
      await close()
      close=null
      await site.startAdapter()
      await site.sync()
      await site.grant(detail)
      site.stopAdapter()
      active=await reconnect()
      close=await startWeb({site:active,adapter:current.adapter,origin:web,cert,key})
      stage='browser_form'
      await page.goto(web+'/login',{waitUntil:'commit'})
      await page.waitForURL(web+'/card')
      await page.locator('#issue').fill(issue)
      await page.getByRole('button',{name:'Открыть'}).click()
      await page.getByText(issue,{exact:true}).waitFor()
      stage='browser_revocation'
      await site.revoke(detail,{offline:true})
      await page.locator('dl dd').first().waitFor({state:'detached',timeout:6500})
      assert.ok(!(await page.locator('body').innerText()).includes(issue))
      assert.deepEqual(await page.evaluate(async()=>[localStorage.length,sessionStorage.length,
        (await caches.keys()).length,(await indexedDB.databases()).length]),[0,0,0,0])
      await context.setOffline(true)
      await assert.rejects(page.goto(web+path),/ERR_INTERNET_DISCONNECTED|ERR_CACHE_MISS/)
      await context.setOffline(false)
      active.client.close()
      active=null
      await site.startAdapter()
      await site.sync()
      await site.grant(summary)
      const onlySummary=await adapter.signIn(site,await site.login())
      await deny(onlySummary.run('detail',{issue}))
      assert.ok((await onlySummary.run('summary')).items.length)
      await site.setMode('standalone')
    }finally{
      await browser?.close()
      await close?.()
      active?.client.close()
      await ch.close()
    }
  })
  console.log(JSON.stringify({fixture:'Shnir-3fp',revision,detailRoute:true,detailOnly:true,summary:false,
    localDenied:true,offlineDenied:true,machineGrant:false,deliveredAfterRevoke:0,cacheReplay:false,peerNavigation:false,joint:false}))
}
main().catch(e=>{
  const line=e.stack?.match(/psina-zmj\.mjs:(\d+):/)?.[1]
  console.error(JSON.stringify({stage,line,error:'fixture_failed'}))
  process.exitCode=1
})
