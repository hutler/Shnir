// Run from the trusted PSina-h0q checkout. Never accept a database URL,
// endpoint, credential or SQL. Only the issuer's disposable lab owns the DB.
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {existsSync,mkdtempSync,readFileSync,writeFileSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {fileURLToPath,pathToFileURL} from 'node:url'
import {scopes} from '../suite/bridge.mjs'
import {supervise} from '../suite/channel.mjs'
import {instance} from '../suite/runtime.mjs'
import {release} from '../suite/profile.mjs'

const root=fileURLToPath(new URL('../',import.meta.url))
const ext=process.platform==='win32'?'.exe':''
const binary=resolve(process.env.SHNIR_NEW||root,'target/debug/shnir'+ext)
const files={
  shnir:binary,
  legacy:resolve(process.env.SHNIR_OLD||'legacy','target/debug/examples/shnir_lab'+ext),
  psina:resolve(process.env.CARGO_TARGET_DIR||'target','debug/psina'+ext),
  cert:resolve(process.env.CARGO_TARGET_DIR||'target','debug/examples/lab-cert'+ext)
}
const load=path=>import(pathToFileURL(resolve(path)).href)
const baseline=process.argv[2]==='--baseline-client'
const clientTest=baseline||process.argv[2]==='--client-test'
const result=data=>console.log(JSON.stringify({fixture:baseline?'Shnir-l2q':clientTest?'Shnir-4i6':'Shnir-8rg',acceptance:false,...data}))
let stage='arguments'

async function main(){
  const [action]=process.argv.slice(2)
  assert.ok(process.argv.length===3&&['--preflight','--disposable-test','--client-test','--baseline-client'].includes(action))
  stage='contract'
  const revision=execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8',windowsHide:true,stdio:'pipe'}).trim()
  const migration=revision==='6cb60438f683eef7b24729b42b917aa33d19a037'
  const installation='shnir-tide',project='tide'
  const detail={object_type:'project',object_id:project,operation:'detail.read'}
  let withLab
  if(baseline){
    assert.equal(revision,'6d813f77055237942dd6a4f6346d32f5f1a4780e')
    withLab=(await load('scripts/product-lab.mjs')).withProduct
  }else{
    assert.ok(migration||revision==='04a1d4b011b1e9a524d35d4d08e42f481f705f84')
    const contract=await load('tests/shnir-detail/contract.mjs')
    assert.equal(contract.installation,installation)
    assert.equal(contract.project,project)
    assert.deepEqual(contract.detail,detail)
    withLab=(await load('tests/shnir-detail/lab.mjs')).withDetailProduct
  }
  const old=scopes(project)
  assert.deepEqual(old.map(t=>t.operation),['summary.read','operator','raw.read'])
  const [summary,operator,raw]=old
  const {seed}=await load('scripts/shnir-lab.mjs')
  assert.equal(typeof withLab,'function')
  assert.equal(typeof seed,'function')
  stage='binaries'
  const missing=Object.keys(files).filter(name=>!existsSync(files[name]))
  if(!missing.includes('shnir')){
    const version=execFileSync(binary,['--version'],{windowsHide:true,stdio:'pipe',encoding:'utf8'}).trim()
    assert.equal(version,'shnir '+release)
  }
  if(action==='--preflight'||missing.length){
    result({stage,revision,contract:true,missing,executed:false})
    if(missing.length)process.exitCode=2
    return
  }
  stage='disposable_lab'
  await withLab(async({lab,db,artists,connect,project:registered})=>{
    assert.equal(registered,project)
    // Read the installed profile in this disposable DB. Never simulate an
    // issuer grant by returning a positive answer from a client stub.
    stage='issuer_profile'
    const {rows}=await db.migrator.query(
      "SELECT psina.profile_operation('shnir','project','detail.read') AS enabled")
    assert.equal(rows[0].enabled,!baseline)
    if(migration){
      const ledger=await db.migrator.query('SELECT max(version) AS version FROM psina.schema_migrations')
      assert.equal(Number(ledger.rows[0].version),38)
    }
    const data=mkdtempSync(join(db.root,'shnir-h0q-'))
    const f=await seed(data)
    for(const name of ['cert.pem','key.pem']){
      writeFileSync(join(data,name),readFileSync(join(db.root,'tls',name)),{mode:0o600,flag:'wx'})
    }
    const {spare}=clientTest?await load('scripts/lode-server.mjs'):{}
    const listen='127.0.0.1:'+(clientTest?await spare():0)
    const web=clientTest?'https://127.0.0.2:'+await spare():null
    const ch=supervise(binary,data,listen)
    try{
      stage='link'
      const actor='artist',subject=artists.a.id
      const ins=instance({products:{shnir:{installation_id:installation,local_project:project}}},
        {actor,subject},ch.call)
      const {adapter}=ins
      assert.equal((await ins.inventory()).linked,false)
      stage='connect'
      const site=await connect({name:'a',kind:'shnir',installation,local_project:project,local_id:actor,
        ...(clientTest?{redirectUri:web+'/callback'}:{}),
        targets:baseline?old:[...old,detail],adapter,prove:()=>adapter.identify(f.operator),inventory:{authorship:[actor]}})
      assert.ok(site.subject===subject&&site.project===project&&site.installation===installation)
      await site.setMode('pilot')
      await site.setMode('managed')
      const inventory=await ins.inventory()
      assert.ok(inventory.linked&&inventory.mode==='managed')
      stage='login'
      const login=await site.login()
      assert.ok(login.claims.sub===subject&&login.claims.azp===site.clientId)
      const check=t=>site.check(login.accessToken,t)
      if(clientTest){
        const {exchange}=await load('scripts/account-lab.mjs')
        const {clientCheck}=await import('./psina-h0q-client.mjs')
        const setStage=name=>{stage=name}
        await clientCheck({site,lab,artist:artists.a,web,listen,data,ins,exchange,f,login,check,
          summary,detail,baseline,setStage})
        return
      }
      stage='detail_only'
      assert.equal(await check(detail),false)
      await site.grant(detail)
      assert.equal(await check(detail),true)
      for(const target of old)assert.equal(await check(target),false)
      assert.equal(await site.check((await site.login(artists.b)).accessToken,detail),false)
      // No inherited summary means there is no product session to open a dump.
      await assert.rejects(adapter.signIn(site,login),{code:'denied'})
      await assert.rejects(site.agent(detail))
      stage='summary_plus_detail'
      await site.grant(summary)
      const session=await adapter.signIn(site,login)
      const file={event:f.files.event,file:'private-dump'}
      const path='/api/v1/projects/tide/events/'+file.event+'/attachments/'+file.file
      const denyDump=async auth=>{
        await assert.rejects(auth.run('dump',file),{code:'denied'})
        await assert.rejects(auth.open(path),{code:'denied'})
      }
      await denyDump(session)
      await assert.rejects(session.run('detail'),{code:'denied'})
      await assert.rejects(session.run('detail.read'),{code:'denied'})

      stage='revoke_in_flight'
      // The boundary below belongs to this test only. Use a real local read
      // as the held payload, never implement a detail handler in the product.
      let delivered=0
      const ready=Promise.withResolvers(),resume=Promise.withResolvers()
      const currentDetails=()=>site.client.state().assignments.filter(r=>r.principal_id===subject&&
        r.project_id===project&&r.local_id===actor&&r.operation===detail.operation&&
        r.object_id===detail.object_id&&r.object_type===detail.object_type)
      const grants=currentDetails()
      assert.equal(grants.length,1)
      async function heldRequest(){
        assert.equal(await check(detail),true)
        const state=site.client.state()
        const decision=await site.send({action:'check',access_token:login.accessToken,
          principal_id:subject,local_id:actor,project_id:project,...detail,
          sequence:state.sequence,generation:state.generation})
        assert.ok(decision.allowed===true&&decision.read===false&&decision.ttl_ms===0)
        const response=await session.run('summary')
        assert.deepEqual(response,{items:[{severity:'error',count:2}]})
        ready.resolve()
        await resume.promise
        if(!await check(detail))return 'denied'
        delivered++
        return 'unexpected_delivery'
      }
      const pending=heldRequest()
      await Promise.race([ready.promise,pending])
      try{
        // Leave the adapter snapshot stale on purpose. The final online
        // decision must reject the old login before the local sync.
        await site.revoke(detail,{offline:true})
        assert.deepEqual(currentDetails(),grants)
      }finally{resume.resolve()}
      assert.equal(await pending,'denied')
      assert.equal(delivered,0)
      await site.sync()
      assert.equal(currentDetails().length,0)
      assert.equal(await check(detail),false)
      assert.equal(await check(summary),true)
      await denyDump(session)

      // Same real file and local operator. Only the two additional, distinct
      // test grants permit reading it, and they never confer detail.read.
      stage='positive_file_control'
      await site.grant(operator)
      await denyDump(await adapter.signIn(site,await site.login()))
      await site.grant(raw)
      const privileged=await adapter.signIn(site,await site.login())
      assert.equal(await check(detail),false)
      const opened=await privileged.open(path)
      assert.ok(Buffer.from(opened.content_base64,'base64').toString()===f.files['private-dump'])
      await assert.rejects(privileged.run('detail'),{code:'denied'})
      await site.setMode('standalone')
    }finally{await ch.close()}
  })
  if(clientTest){
    result({stage:'client_complete',revision,migration,installation,project,executed:true,
      localDenied:true,summaryGranted:true,detailGranted:!baseline,cacheReplay:false,detailRoute:false})
    return
  }
  result({stage:'fixture_complete',revision,migration,installation,project,detail,executed:true,
    detailRoute:false,detailOnlyDump:false,positiveFileControl:true,deliveredAfterRevoke:0})
}

main().catch(()=>{
  // Never emit credentials, account names, payloads or raw library errors.
  result({stage,error:'fixture_failed'})
  process.exitCode=1
})
