import assert from 'node:assert/strict'
import {mkdtempSync,readFileSync,writeFileSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {createServer} from 'node:net'
import {once} from 'node:events'
import {withProduct} from '../target/psina/scripts/product-lab.mjs'
import {exchange} from '../target/psina/scripts/account-lab.mjs'
import {seed} from '../target/psina/scripts/shnir-lab.mjs'
import {supervise} from '../suite/channel.mjs'
import {instance,libraries,connect as restore} from '../suite/runtime.mjs'
import {scopes} from '../suite/bridge.mjs'
import {startWeb} from '../suite/web.mjs'

const binary=resolve('../debug/shnir'+(process.platform==='win32'?'.exe':''))
const libs=await libraries(process.cwd())
await withProduct(async({lab,db,artists,owner:admin,product,connect})=>{
  if(process.env.SHNIR_ENROLL!=='0')await (await import('./psina-enroll.mjs')).provision({lab,db,artists,owner:admin,product,binary})
  const root=mkdtempSync(join(db.root,'shnir-')),f=await seed(root)
  const tls=name=>readFileSync(join(db.root,'tls',name+'.pem'))
  for(const name of ['cert','key'])writeFileSync(join(root,name+'.pem'),tls(name))
  const ch=supervise(binary,root,'127.0.0.1:0')
  let close,active,peers
  try{
    const probe=createServer().listen(0,'127.0.0.2')
    await once(probe,'listening')
    const origin='https://127.0.0.2:'+probe.address().port
    probe.close()
    const installation='shnir-tide',project='tide',targets=scopes(project)
    const p={web_origin:origin,products:{shnir:{installation_id:installation,local_project:project}}}
    const owner={actor:'artist',subject:artists.a.id}
    const ins=instance(p,owner,ch.call),adapter=ins.adapter
    assert.equal((await ins.inventory()).linked,false)
    const site=await connect({installation,kind:'shnir',local_id:owner.actor,local_project:project,
      targets,adapter,prove:()=>adapter.identify(f.operator),inventory:{authorship:['artist']},
      redirectUri:origin+'/callback'})
    await site.setMode('pilot')
    await site.setMode('managed')
    await site.grant(targets[0])
    const privileged=process.env.SHNIR_TEST_OPERATOR==='1'
    if(privileged)await site.grant(targets.slice(1))
    assert.equal((await ins.inventory()).mode,'managed')
    if(process.env.SHNIR_PEERS==='1'){
      peers=await (await import('./psina-peers.mjs')).peers({connect,db,shnir:site})
    }
    const agent=await site.agent(targets[0],{},{max_uses:3})
    p.project_id=site.project
    p.issuer=site.issuer
    p.products.shnir.client_id=site.clientId
    const send=libs.createTransport({origin:lab.adapterBase,installation,ca:lab.ca,cert:tls('a-cert'),key:tls('a-key')})
    site.stopAdapter()
    const resumed=instance(p,owner,ch.call)
    let offline=false
    const transport=body=>{if(offline)throw Error('offline');return send(body)}
    active=await restore(resumed,p,{...libs,send:transport,ca:lab.ca,clientSecret:site.clientSecret,
      stateFile:join(db.root,'shnir-a.sqlite'),verifyRecovery:async()=>false})
    close=await startWeb({site:active,adapter:resumed.adapter,origin,cert:tls('cert'),key:tls('key')})
    await (await import('./psina-browser.mjs')).browserCheck({lab,artist:artists.a,origin,cert:tls('cert'),nativeLogin:libs.nativeLogin})
    const cookie=r=>r.headers['set-cookie'][0].split(';')[0]
    const login=await exchange(origin+'/login',lab.ca,'GET')
    const callback=await site.authorize(login.headers.location)
    const finish=()=>exchange(callback,lab.ca,'GET',{Cookie:cookie(login)})
    const r=await finish()
    assert.equal(r.status,303)
    assert.equal((await finish()).status,403)
    const foreign=await exchange(origin+'/login',lab.ca,'GET')
    const wrong=await site.authorize(foreign.headers.location,artists.b)
    assert.equal((await exchange(wrong,lab.ca,'GET',{Cookie:cookie(foreign)})).status,403)
    assert.equal((await exchange(origin+'/login?return=https://other.invalid',lab.ca,'GET')).status,401)
    const get=path=>exchange(origin+path,lab.ca,'GET',{Cookie:cookie(r)})
    for(const path of ['/issues/unknown','/events/'+f.files.event,'/evidence/lode','/evidence/smelter']){
      const detail=await get(path)
      assert.equal(detail.status,403)
      assert.deepEqual(JSON.parse(detail.raw),{error:'unsupported_operation',required:'detail.read'})
      assert.equal(detail.headers.location,undefined)
    }
    console.log('PASS detail.read closed including both peers',privileged?'operator + raw':'summary only')
    const expected={items:[{severity:'error',count:2}]}
    assert.deepEqual(JSON.parse((await get('/summary')).raw),expected)
    offline=true
    assert.equal((await get('/summary')).status,403)
    assert.equal((await ins.inventory()).mode,'managed')
    offline=false
    const raw=await get('/api/v1/projects/tide/events/'+f.files.event+'/attachments/private-dump')
    assert.equal(raw.status,privileged?200:403)
    if(privileged)assert.ok(Buffer.from(raw.raw).toString()===f.files['private-dump'])
    const proof=agent.proof()
    const proof_file=join(db.root,'proof.json')
    writeFileSync(proof_file,JSON.stringify(agent.proof()),{mode:0o600})
    const {summary}=await import('../suite/agent.mjs')
    const config={proof_file,ca:join(db.root,'tls','ca.pem')}
    await assert.rejects(summary({...p,project_id:'other'},config),/binding_mismatch/)
    assert.deepEqual(await summary(p,config),expected)
    await assert.rejects(summary(p,config))
    const post=()=>exchange(origin+'/machine/summary',lab.ca,'POST',{'Content-Type':'application/json'},JSON.stringify(proof))
    assert.equal((await post()).status,200)
    assert.equal((await post()).status,403)
    await site.revoke(targets[0],{offline:true})
    const start=performance.now()
    assert.equal((await get('/summary')).status,403)
    console.log('Revoked active read denied (ms)',Math.ceil(performance.now()-start))
    assert.equal((await get('/export')).status,403)
    assert.equal((await exchange(origin+'/logout',lab.ca,'POST',{Origin:origin,Cookie:cookie(r)})).status,200)
    assert.equal((await get('/summary')).status,401)
    active.client.close()
    active=null
    await site.startAdapter()
    await peers?.check()
    await site.setMode('standalone')
    assert.equal((await ins.inventory()).mode,'standalone')
    console.log('PASS Shnir process, OIDC, online revoke, signed agent, replay, raw policy, rollback')
  }finally{
    await close?.()
    active?.client.close()
    await ch.close()
    await peers?.close()
  }
})
