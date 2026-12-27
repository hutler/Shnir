// Both hosts use the artist's existing PSina browser session. They get different
// OIDC clients, different product cookies and independent local identities.
import assert from 'node:assert/strict'
import {randomBytes} from 'node:crypto'
import {lodeServer} from '../target/psina/scripts/lode-server.mjs'
import {seed as depot,target,adjacent} from '../target/psina/scripts/lode-depot.mjs'
import {scope} from '../target/psina/adapters/lode/work.mjs'
import {bridge} from '../target/psina/adapters/smelter/bridge.mjs'
import {seed,launch,hash} from '../target/psina/scripts/smelter-store.mjs'

export async function peers({connect,db,shnir}){
  const source=await lodeServer(db,'a')
  let host
  const close=async()=>{try{await host?.close()}finally{await source.close()}}
  try{
    await depot(source)
    // M10 only implements a registered revision for human reads.
    const revision={object_type:'revision',object_id:'rev2',operation:'revision.read'}
    const lode=await connect({targets:[revision],peerName:'b',installation:source.installation,local_id:source.local_id,
      prove:source.prove,adapter:source.adapter,redirectUri:'https://127.0.0.3:8443/callback'})
    lode.loginTarget=lode.targets[0]
    await lode.setMode('pilot')
    await lode.setMode('managed')
    await lode.grant(revision)
    const user=await lode.login()
    const ls=await source.adapter.signIn(lode,user)
    const work=scope({adapter:source.adapter,installation:lode.installation,project:lode.project,send:lode.send,
      objects:new Map([['rev2',target]]),executors:new Map()})
    const read=()=>work.read(ls.token,'rev2',target)
    const pinned=await read()
    assert.equal(pinned.revision,2)
    assert.equal(pinned.path,target.path)
    assert.match(pinned.object_id,/^[a-f0-9]{64}$/)
    assert.equal(pinned.size,Buffer.byteLength('Environment\n'))
    assert.equal(Buffer.from(pinned.prefix_base64,'base64').toString(),'Environment\n')
    // A real preview still lacks the depot identity required for navigation.
    assert.equal(Object.hasOwn(pinned,'depot_id'),false)
    for(const delta of [{revision:3},{depot:'other'},{branch:'other'}]){
      await assert.rejects(work.read(ls.token,'rev2',{...target,...delta}))
    }
    assert.deepEqual(lode.targets,[revision])
    await assert.rejects(source.adapter.read(ls.token,{object_type:'path',object_id:'assets',operation:'path.read'},target))
    console.log('PASS Lode revision-only login, pinned r2 and direct path.read denial')
    await assert.rejects(work.read(ls.token,'rev2',adjacent))

    const store=seed(db.root)
    host=launch(store.root)
    const code=randomBytes(32).toString('hex'),project='tide',installation='smelter'
    const accounts=new Map([['art',{project,digest:hash(code),rights:['runs.read'],channels:[]}]])
    const adapter=bridge({installation,accounts,call:host.call})
    const runs={object_type:'project',object_id:project,operation:'runs.read'}
    const sm=await connect({peerName:'c',installation,kind:'smelter',local_id:'art',local_project:project,adapter,
      targets:[runs],prove:()=>adapter.identify(code),redirectUri:'https://127.0.0.1:8443/callback'})
    await sm.setMode('pilot')
    await sm.setMode('managed')
    await sm.grant(runs)
    assert.equal(store.schema(),1009)
    assert.equal(new Set([sm.clientId,lode.clientId,shnir.clientId]).size,3)
    assert.ok(lode.subject===shnir.subject&&sm.subject===shnir.subject)
    // M14 defers the online audience decision to the first read.
    await assert.rejects(async()=> (await adapter.signIn(sm,user)).run('runs',{limit:1,offset:0}))
    const reader=await adapter.signIn(sm,await sm.login())
    const list=()=>reader.run('runs',{limit:1,offset:0})
    assert.equal((await list()).total,2)
    return {close,async check(){
      assert.equal((await read()).object_id,pinned.object_id)
      assert.equal((await list()).total,2)
      await sm.revoke(runs)
      await assert.rejects(list())
      assert.equal((await read()).object_id,pinned.object_id)
      await lode.revoke(revision)
      await assert.rejects(read())
      store.checkHistory()
      console.log('PASS one PSina account, three isolated clients, pinned revision, independent online revocation')
    }}
  }catch(error){await close();throw error}
}
